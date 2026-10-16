/** 知更鸟图标：简洁的圆角方块 + 鸟形剪影，避免依赖外部资源。 */
export default function Logo({ size = 20 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      aria-hidden="true"
    >
      <rect width="24" height="24" rx="6" fill="#4f46e5" />
      <path
        d="M8.5 15.5c2.2 1.2 5 .9 6.8-1 1.4-1.5 2.2-3.6 2.4-5.9-1.9.6-3.4.2-4.6-1.1-.6-.7-1.4-1.1-2.3-1.1-2 0-3.6 1.6-3.6 3.6 0 .8.3 1.6.8 2.2-.4.9-1 1.6-1.7 2.1.9.5 1.5.9 2.2 1.2Z"
        fill="#fff"
      />
      <circle cx="15.4" cy="9.2" r="0.9" fill="#4f46e5" />
    </svg>
  );
}
