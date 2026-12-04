pub(super) fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else if is_avif(bytes) {
        Some("image/avif")
    } else {
        None
    }
}

fn is_avif(bytes: &[u8]) -> bool {
    let brand = |brand: &[u8]| matches!(brand, b"avif" | b"avis");
    if bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let Some(size) = bytes.first_chunk::<4>().copied().map(u32::from_be_bytes) else {
        return false;
    };
    let (major_offset, box_end) = match size {
        0 => (8, bytes.len()),
        1 => {
            let Some(size) = bytes
                .get(8..16)
                .and_then(<[u8]>::first_chunk::<8>)
                .copied()
                .map(u64::from_be_bytes)
                .and_then(|size| usize::try_from(size).ok())
            else {
                return false;
            };
            (16, size)
        }
        size => (8, size as usize),
    };
    let major_end = major_offset + 4;
    let brands_start = major_end + 4;
    box_end >= major_end
        && box_end <= bytes.len()
        && (bytes.get(major_offset..major_end).is_some_and(brand)
            || bytes
                .get(brands_start..box_end)
                .is_some_and(|brands| brands.chunks_exact(4).any(brand)))
}

#[cfg(test)]
mod tests {
    use super::sniff;

    #[test]
    fn avif_brands_belong_to_the_file_type_box() {
        for (bytes, expected) in [
            (b"\0\0\0\x0cftypavis".as_slice(), Some("image/avif")),
            (b"\0\0\0\x14ftypmif1\0\0\0\0avif", Some("image/avif")),
            (b"\0\0\0\x14ftypmif1\0\0\0\0avis", Some("image/avif")),
            (b"\0\0\0\x10ftypmif1\0\0\0\0avif", None),
            (b"\0\0\0\x14ftypmif1\0\0\0\0avi", None),
            (b"\0\0\0\x20ftypavif\0\0\0\0", None),
            (b"\0\0\0\x01ftyp\0\0\0\0\0\0\0\x20avis", None),
            (b"\0\0\0\x10ftypmif1avif", None),
        ] {
            assert_eq!(sniff(bytes), expected, "{bytes:?}");
        }
    }
}
