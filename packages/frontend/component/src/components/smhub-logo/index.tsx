import type { SVGProps } from 'react';

export interface SMHubLogoProps extends SVGProps<SVGSVGElement> {
  fontSize?: number | string;
}

export const SMHubLogo = ({
  width = '1em',
  height = '1em',
  fontSize,
  style,
  ...props
}: SMHubLogoProps) => (
  <svg
    xmlns="http://www.w3.org/2000/svg"
    viewBox="0 0 64 64"
    width={width}
    height={height}
    style={{
      display: 'inline-block',
      flexShrink: 0,
      ...(fontSize !== undefined ? { fontSize } : {}),
      ...style,
    }}
    aria-label="SMHUB"
    {...props}
  >
    <rect width="64" height="64" rx="14" fill="#6663FD" />
    {/* S */}
    <path
      d="M19.8 14.5c4.6 0 7.4 2.7 7.4 7.6v3.7h-5.6v-3.9c0-1.6-.6-2.4-1.8-2.4s-1.8.8-1.8 2.4v2.3c0 1.8.8 3 3.1 4.6l2.5 1.8c2.9 2.1 4.1 4.2 4.1 7.7v3.6c0 5.1-2.9 7.8-7.9 7.8s-7.9-2.7-7.9-7.8v-4.7h5.7v4.9c0 1.6.7 2.4 2 2.4s2-.8 2-2.4v-3.1c0-1.9-.7-3.1-3-4.7l-2.6-1.8c-2.9-2.1-4.1-4.1-4.1-7.6v-2.6c0-5 2.8-7.8 7.9-7.8z"
      fill="#FDF7E7"
    />
    {/* M */}
    <path
      d="M30.5 15h6.1l2.7 19.6h.2L42.2 15h6.1v34h-5.2V26.4h-.2l-2.9 22.6h-1.8l-2.9-22.6h-.2V49h-4.6V15z"
      fill="#FDF7E7"
    />
    {/* ! */}
    <rect x="51.2" y="15" width="5.3" height="26.2" rx="1.2" fill="#CFFF5E" />
    <rect x="51.2" y="43.7" width="5.3" height="5.3" rx="1.2" fill="#CFFF5E" />
  </svg>
);

export default SMHubLogo;
