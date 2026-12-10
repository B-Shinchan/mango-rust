import { X } from 'lucide-react';
import type { MangoNotification } from '../core/types';

interface MangonagToastProps {
  notification: MangoNotification | null;
  onDismiss: () => void;
}

export function MangonagToast({ notification, onDismiss }: MangonagToastProps) {
  if (!notification) return null;

  const tone =
    notification.type === 'error'
      ? 'border-[#AD401F] bg-[#261612] text-[#F6CEC4]'
      : notification.type === 'warning'
        ? 'border-[#C68B2C] bg-[#241D13] text-[#F5DFB6]'
        : 'border-[#E5A424] bg-[#221D16] text-[#F5F1EB]';

  return (
    <div
      role="status"
      aria-live="polite"
      className={`fixed bottom-4 right-4 z-50 max-w-sm rounded-md border px-4 py-3 shadow-xl flex items-start gap-3 ${tone}`}
    >
      <div className="min-w-0 flex-1">
        <p className="font-mono text-[11px] opacity-75">
          mangonag · {notification.type}
        </p>
        <p className="text-xs font-medium mt-0.5 leading-relaxed">{notification.message}</p>
      </div>
      <button
        type="button"
        onClick={onDismiss}
        aria-label="Dismiss notification"
        className="p-1 rounded hover:bg-white/10 shrink-0"
      >
        <X className="w-3.5 h-3.5" />
      </button>
    </div>
  );
}
