export function CybionMark({ className, unreadCount = 0 }: { className?: string; unreadCount?: number }) {
  // Rendering the red dot inside the SVG itself lets @zccz14/ux AppLayout mirror
  // the exact mark into the browser tab favicon via MutationObserver(childList).
  const hasUnread = unreadCount > 0
  return <svg aria-hidden="true" className={className} viewBox="0 0 64 64">
    <path d="M32 13.8 L53 50.2 L11 50.2 Z" fill="none" stroke="currentColor" strokeWidth="9" strokeLinejoin="round" />
    {hasUnread && <circle data-slot="unread-dot" cx="52" cy="14" r="10" fill="#ef4444" />}
  </svg>
}
