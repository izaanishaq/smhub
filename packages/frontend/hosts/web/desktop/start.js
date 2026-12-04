import { createIdbWorkspaceStorage } from '../src/idb-storage.js';

const defaultFonts = [
  'Inter-VariableFont_slnt,wght.ttf',
  'IBMPlexMono-Regular.ttf',
  'IBMPlexMono-Bold.ttf',
  'IBMPlexMono-Italic.ttf',
  'IBMPlexMono-BoldItalic.ttf',
  'NotoSansArabic-Regular.ttf',
  'NotoSansHebrew-Regular.ttf',
].map(name => '/assets/fonts/' + name);

const serifFonts = {
  serif: '/assets/fonts/SourceSerif4-VariableFont_opsz,wght.ttf',
  serifItalic: '/assets/fonts/SourceSerif4-Italic-VariableFont_opsz,wght.ttf',
};

export function desktopFontUrls(manifest, legacyFonts) {
  const base = [
    'latin',
    'mono',
    'monoBold',
    'monoItalic',
    'monoBoldItalic',
    'arabic',
    'hebrew',
  ].map(key => manifest?.[key]);
  const hasManifest = base.every(url => typeof url === 'string' && url.length);
  const urls = hasManifest ? base : [...(legacyFonts ?? defaultFonts)];
  for (const [key, fallback] of Object.entries(serifFonts)) {
    const url = manifest?.[key];
    if (typeof url === 'string' && url.length) {
      urls.push(url);
    } else if (!hasManifest && legacyFonts == null) {
      urls.push(fallback);
    }
  }
  return [...new Set(urls)];
}

async function fetchFont(url) {
  const response = await fetch(url);
  if (!response.ok)
    throw new Error(`Font ${url} returned HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

/**
 * Opens the IndexedDB document store of each desktop workspace and reads every
 * stored update frame, and the stored media of each workspace that holds a
 * document. Returns `null` when the browser gives no IndexedDB, so the desktop
 * runs in memory only.
 *
 * The media, updates, and deletions queued in one task go to IndexedDB in one
 * transaction per workspace that issues every request at once
 * (`writeDocOpsNow`), so media and the document updates that refer to it
 * commit or roll back together, and a `flush()` from a `pagehide` handler can
 * commit while the page unloads. After a quota failure, a workspace keeps its
 * changes in call order and starts no transaction until a deletion, a
 * `retryBlobWrites()`, or a `flush()` writes all of them in one transaction.
 *
 * @param {string[]} workspaceIds
 * @param {{ indexedDB?: IDBFactory, location?: Location, history?: History }} [env]
 */
export async function openDesktopStore(workspaceIds, env = globalThis) {
  const indexedDB = env.indexedDB;
  if (!indexedDB || typeof indexedDB.open !== 'function') return null;
  /** @type {() => void} */
  let markSeeded = () => {};
  /** @type {Map<string, ReturnType<typeof createIdbWorkspaceStorage>>} */
  const storages = new Map();
  /** @type {Map<string, Map<string, Uint8Array[]>>} */
  const frames = new Map();
  /** @type {Map<string, Map<string, Uint8Array>>} */
  const initialBlobs = new Map();
  try {
    for (const id of workspaceIds) {
      const storage = createIdbWorkspaceStorage({
        flavour: 'local',
        type: 'workspace',
        id,
        indexedDB,
        onDocWriteFailure: () => markSeeded(),
      });
      storages.set(id, storage);
      await storage.open();
      const docs = await storage.getAllDocsRaw();
      frames.set(id, docs);
      // No document of an empty workspace refers to the stored media.
      initialBlobs.set(
        id,
        docs.size ? await storage.getAllBlobsRaw() : new Map()
      );
    }
  } catch (error) {
    console.error('AFFiNE Desktop keeps this session in memory only', error);
    for (const storage of storages.values()) storage.close();
    return null;
  }

  /** @typedef {{ docId: string, bin: Uint8Array } | { docId: string, delete: true }} DocOp */
  /** Document changes of each workspace that no transaction carries yet, in call order. */
  /** @type {Map<string, DocOp[]>} */
  const queued = new Map();
  /** Media of each workspace that no transaction carries yet, newest bytes only. */
  /** @type {Map<string, Map<string, Uint8Array>>} */
  const pendingBlobs = new Map();
  /** Workspaces with changes since their last write started. */
  /** @type {Set<string>} */
  const ready = new Set();
  /** @type {Set<Promise<void>>} */
  const inFlight = new Set();
  /** @type {Set<Set<Promise<void>>>} */
  const flushes = new Set();
  /** Workspaces that the store held no document of and that no write committed to yet. */
  const unseeded = new Set(workspaceIds.filter(id => !frames.get(id)?.size));
  /** @type {Promise<void>} */
  const seeded = unseeded.size
    ? new Promise(resolve => {
        markSeeded = resolve;
      })
    : Promise.resolve();

  const writeFailed = error => {
    if (error?.name !== 'QuotaExceededError') {
      console.error('AFFiNE Desktop could not save a change', error);
    }
    markSeeded();
  };

  let flushScheduled = false;
  const scheduleFlush = () => {
    if (flushScheduled) return;
    flushScheduled = true;
    queueMicrotask(() => {
      flushScheduled = false;
      writeWorkspaces(ready);
    });
  };

  const changed = id => {
    ready.add(id);
    scheduleFlush();
  };

  const enqueue = (workspaceId, op) => {
    const ops = queued.get(workspaceId) ?? [];
    ops.push(op);
    queued.set(workspaceId, ops);
    changed(workspaceId);
  };

  /** @type {Map<string, Promise<ReturnType<typeof createIdbWorkspaceStorage>>>} */
  const opening = new Map();
  /**
   * Starts one transaction per workspace with its queued media and document
   * changes. With `retry`, it also writes the changes that a workspace keeps
   * after a quota failure, in the same transaction.
   *
   * @param {Iterable<string>} ids
   * @param {boolean} [retry]
   */
  const writeWorkspaces = (ids, retry = false) => {
    for (const id of ids) {
      ready.delete(id);
      const ops = [
        ...[...(pendingBlobs.get(id) ?? [])].map(([blobKey, data]) => ({
          blobKey,
          data,
        })),
        ...(queued.get(id) ?? []),
      ];
      pendingBlobs.delete(id);
      queued.delete(id);
      const openAndWrite = (target) => {
        const sent = ops.length ? target.writeDocOpsNow(ops) : null;
        const replay = retry ? target.retryPausedWrites() : null;
        // A paused workspace keeps `sent` for the replay and rejects it at once.
        if (replay && sent) void sent.catch(() => {});
        return replay ?? sent;
      };
      const storage = storages.get(id);
      let write;
      try {
        if (!storage) {
          let pendingOpen = opening.get(id);
          if (!pendingOpen) {
            const opened = createIdbWorkspaceStorage({
              flavour: 'local',
              type: 'workspace',
              id,
              indexedDB,
              onDocWriteFailure: () => markSeeded(),
            });
            pendingOpen = opened.open().then(
              () => {
                storages.set(id, opened);
                opening.delete(id);
                return opened;
              },
              (error) => {
                opening.delete(id);
                throw error;
              }
            );
            opening.set(id, pendingOpen);
          }
          write = pendingOpen.then((opened) => openAndWrite(opened));
        } else {
          write = openAndWrite(storage);
        }
      } catch (error) {
        write = Promise.reject(error);
      }
      if (!write) continue;
      const written = write.finally(() => inFlight.delete(written));
      inFlight.add(written);
      for (const writes of flushes) writes.add(written);
      void written.then(() => {
        if (unseeded.delete(id) && !unseeded.size) markSeeded();
      }, writeFailed);
    }
  };

  const flush = () => {
    const writes = new Set(inFlight);
    flushes.add(writes);
    const flushed = (async () => {
      try {
        writeWorkspaces(new Set([...storages.keys(), ...ready]), true);
        while (writes.size) {
          const batch = [...writes];
          writes.clear();
          await Promise.all(batch);
          writeWorkspaces(ready);
        }
      } finally {
        flushes.delete(writes);
      }
    })();
    void flushed.catch(() => {});
    return flushed;
  };

  return {
    docIds: workspaceId => [...(frames.get(workspaceId)?.keys() ?? [])],
    docFrames: (workspaceId, docId) =>
      frames.get(workspaceId)?.get(docId) ?? [],
    blobIds: workspaceId => [...(initialBlobs.get(workspaceId)?.keys() ?? [])],
    blobBytes: (workspaceId, blobId) =>
      initialBlobs.get(workspaceId)?.get(blobId),
    releaseInitialFrames() {
      frames.clear();
      initialBlobs.clear();
    },
    putBlob(workspaceId, blobId, bytes) {
      const blobs = pendingBlobs.get(workspaceId) ?? new Map();
      blobs.set(blobId, bytes);
      pendingBlobs.set(workspaceId, blobs);
      changed(workspaceId);
    },
    retryBlobWrites() {
      void flush();
    },
    pushUpdate(workspaceId, docId, bin) {
      enqueue(workspaceId, { docId, bin });
    },
    deleteDoc(workspaceId, docId) {
      enqueue(workspaceId, { docId, delete: true });
    },
    setRoute(workspaceId, docId, tagId, collectionId) {
      if (!env.location || !env.history) return;
      const url = new URL(env.location.href);
      if (
        !docId ||
        url.searchParams.get('workspace') !== workspaceId ||
        url.searchParams.get('doc') !== docId
      ) {
        for (const key of ['mode', 'blockIds', 'elementIds']) {
          url.searchParams.delete(key);
        }
      }
      url.searchParams.set('workspace', workspaceId);
      for (const key of ['doc', 'tag', 'collection']) {
        url.searchParams.delete(key);
      }
      if (docId) url.searchParams.set('doc', docId);
      else if (tagId) url.searchParams.set('tag', tagId);
      else if (collectionId) url.searchParams.set('collection', collectionId);
      env.history.replaceState(env.history.state, '', url);
    },
    reportError(message) {
      console.error(
        'AFFiNE Desktop could not open the stored workspaces',
        message
      );
      markSeeded();
    },
    /**
     * Resolves when a write to each workspace that the store held no
     * document of has committed, or after the first failed write.
     */
    seeded,
    /** Starts queued writes now and waits for writes queued during the flush. */
    flush,
  };
}

const DOC_MODE_KEY = 'affine:desktop:default-doc-mode';
const THEME_KEY = 'affine:desktop:theme-preference';

function desktopHost(env, params, media) {
  const read = key => {
    try {
      return env.localStorage?.getItem(key);
    } catch {
      return null;
    }
  };
  const theme = read(THEME_KEY);
  const queryTheme = params.get('theme');
  const mode = params.get('mode');
  const ids = key => [
    ...new Set(
      params
        .getAll(key)
        .flatMap(value => value.split(','))
        .filter(Boolean)
    ),
  ];
  return {
    initialTagId: params.get('tag') || undefined,
    initialCollectionId: params.get('collection') || undefined,
    initialBlockIds: ids('blockIds'),
    initialElementIds: ids('elementIds'),
    initialDocMode: mode === 'page' || mode === 'edgeless' ? mode : undefined,
    defaultDocMode: read(DOC_MODE_KEY) === 'edgeless' ? 'edgeless' : 'page',
    themePreference: ['light', 'dark', 'system'].includes(theme)
      ? theme
      : queryTheme === 'light' || queryTheme === 'dark'
        ? queryTheme
        : 'system',
    savePreferences(mode, preference) {
      try {
        if (mode !== undefined) env.localStorage?.setItem(DOC_MODE_KEY, mode);
        if (preference !== undefined) {
          env.localStorage?.setItem(THEME_KEY, preference);
        }
      } catch {
        // The mounted desktop keeps its settings when browser storage is unavailable.
      }
    },
    onSplitClosed: () => clearDesktopSplit(env),
    watchSystemTheme(callback) {
      media?.addEventListener('change', event => callback(event.matches));
    },
  };
}

export async function startDesktop(
  wasm,
  fontUrls = desktopFontUrls(),
  search,
  prefersDark,
  preview,
  openStore = openDesktopStore,
  locks = globalThis.navigator?.locks,
  env = globalThis
) {
  const [, fonts] = await Promise.all([
    wasm.default(),
    Promise.all(fontUrls.map(fetchFont)),
  ]);
  for (const bytes of fonts) {
    wasm.register_web_desktop_font(bytes);
    preview.registerFont(bytes);
  }
  const params = new URLSearchParams(search);
  const split = params.get('split');
  // Tabs of one origin read the stores and seed the empty workspaces one at a
  // time: a tab holds the lock until its seed writes commit or a write fails.
  // Later tabs can read any seed that committed. Without
  // `navigator.locks`, two seeds merge to the content of one seed.
  const mount = async () => {
    const store = await openStore(wasm.web_desktop_workspace_ids());
    const media = env.matchMedia?.('(prefers-color-scheme: dark)');
    try {
      wasm.wasm_desktop_main(
        media?.matches ?? prefersDark,
        split === 'true' || split === '1',
        params.get('workspace') || undefined,
        params.get('doc') || undefined,
        store ?? undefined,
        Date.now(),
        desktopHost(env, params, media)
      );
    } finally {
      store?.releaseInitialFrames?.();
    }
    await store?.seeded;
    return store;
  };
  return typeof locks?.request === 'function'
    ? locks.request(DESKTOP_START_LOCK, mount)
    : mount();
}

/** Removes a closed split from the current URL without adding a history entry. */
export function clearDesktopSplit(env) {
  const url = new URL(env.location.href);
  if (!url.searchParams.has('split')) return;
  url.searchParams.delete('split');
  env.history.replaceState(env.history.state, '', url);
}

/** Name of the Web Locks API lock that desktop startup holds. */
export const DESKTOP_START_LOCK = 'affine-desktop:start';

/**
 * Writes every queued change of the desktop to IndexedDB before the page is
 * hidden or unloaded.
 *
 * @param {{ flush_web_desktop: () => void }} wasm
 * @param {{ flush: () => Promise<void> } | null} store
 * @param {Window} win
 */
export function flushDesktopOnHide(wasm, store, win) {
  if (!store) return;
  const flush = () => {
    wasm.flush_web_desktop();
    void store.flush();
  };
  win.addEventListener('pagehide', flush);
  win.addEventListener('beforeunload', flush);
  win.document.addEventListener('visibilitychange', () => {
    if (win.document.visibilityState === 'hidden') flush();
  });
}
