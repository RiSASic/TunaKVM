import React from 'react';
import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';
import { useTunaKvmStore } from '@/store/useTunaKvmStore';

export const Card: React.FC<{
  className?: string;
  children: React.ReactNode;
}> = ({ className = '', children }) => (
  <div
    className={`rounded-xl border border-[#E6E8EE] bg-[#FFFFFF] shadow-[0_1px_2px_rgba(15,23,42,0.03)] dark:border-[#2C303A] dark:bg-[#20232A] dark:shadow-none ${className}`}
  >
    {children}
  </div>
);

export const Switch: React.FC<{
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
  ariaLabel?: string;
}> = ({ checked, disabled, onChange, ariaLabel }) => (
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    aria-label={ariaLabel}
    disabled={disabled}
    onClick={() => !disabled && onChange(!checked)}
    className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors ${
      checked
        ? 'border-[#2563EB] bg-[#2563EB] dark:border-[#3B82F6] dark:bg-[#3B82F6]'
        : 'border-[#D1D5DB] bg-[#E5E7EB] dark:border-[#3E4350] dark:bg-[#323640]'
    } ${disabled ? 'cursor-not-allowed opacity-45' : 'cursor-pointer'}`}
  >
    <span
      className={`inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform ${
        checked ? 'translate-x-4' : 'translate-x-0.5'
      }`}
    />
  </button>
);

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red';

const TONE_MAP: Record<BadgeTone, string> = {
  neutral:
    'border-[#E5E7EB] bg-[#F4F5F7] text-[#6B7280] dark:border-[#343844] dark:bg-[#1A1C22] dark:text-[#9CA3AF]',
  blue: 'border-blue-200 bg-[#EFF6FF] text-[#2563EB] dark:border-blue-500/30 dark:bg-blue-500/15 dark:text-[#60A5FA]',
  green:
    'border-emerald-200 bg-emerald-50 text-emerald-700 dark:border-emerald-500/30 dark:bg-emerald-500/15 dark:text-emerald-400',
  amber:
    'border-amber-200 bg-amber-50 text-amber-700 dark:border-amber-500/30 dark:bg-amber-500/15 dark:text-amber-300',
  red: 'border-red-200 bg-red-50 text-red-600 dark:border-red-500/30 dark:bg-red-500/15 dark:text-red-400',
};

export const Badge: React.FC<{
  tone?: BadgeTone;
  title?: string;
  className?: string;
  children: React.ReactNode;
}> = ({ tone = 'neutral', title, className = '', children }) => (
  <span
    title={title}
    className={`inline-flex shrink-0 items-center gap-1 rounded-md border px-2 py-0.5 text-[11px] font-medium leading-4 whitespace-nowrap ${TONE_MAP[tone]} ${className}`}
  >
    {children}
  </span>
);

export function SegmentedControl<T extends string>({
  value,
  options,
  onChange,
  disabled,
}: {
  value: T;
  options: Array<{ value: T; label: string }>;
  onChange: (val: T) => void;
  disabled?: boolean;
}) {
  return (
    <div className="inline-flex rounded-lg border border-[#E5E7EB] bg-[#F4F5F7] p-0.5 dark:border-[#343844] dark:bg-[#16181D]">
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            disabled={disabled}
            onClick={() => onChange(opt.value)}
            className={`rounded-md px-3 py-1.5 text-xs font-medium whitespace-nowrap transition-colors ${
              active
                ? 'border border-[#E5E7EB] bg-[#FFFFFF] text-[#111827] dark:border-[#3E4350] dark:bg-[#2A2D36] dark:text-[#F3F4F6]'
                : 'border border-transparent text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:text-[#F3F4F6]'
            } ${disabled ? 'cursor-not-allowed opacity-50' : 'cursor-pointer'}`}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

export const ToastHost: React.FC = () => {
  const toasts = useTunaKvmStore((s) => s.toasts);
  const dismiss = useTunaKvmStore((s) => s.dismissToast);

  if (toasts.length === 0) return null;

  return (
    <div className="fixed bottom-4 right-4 z-50 flex w-96 max-w-[calc(100vw-2rem)] flex-col gap-2">
      {toasts.map((t) => {
        const Icon =
          t.kind === 'success'
            ? CheckCircle2
            : t.kind === 'error'
              ? AlertCircle
              : t.kind === 'warn'
                ? AlertTriangle
                : Info;
        const border =
          t.kind === 'error'
            ? 'border-red-300 dark:border-red-500/50'
            : t.kind === 'warn'
              ? 'border-amber-300 dark:border-amber-500/50'
              : t.kind === 'success'
                ? 'border-emerald-300 dark:border-emerald-500/50'
                : 'border-[#E5E7EB] dark:border-[#2D313A]';
        const iconColor =
          t.kind === 'error'
            ? 'text-[#EF4444]'
            : t.kind === 'warn'
              ? 'text-[#F59E0B]'
              : t.kind === 'success'
                ? 'text-[#10B981]'
                : 'text-[#2563EB] dark:text-[#3B82F6]';
        return (
          <div
            key={t.id}
            className={`flex items-start gap-2.5 rounded-xl border bg-[#FFFFFF] px-3.5 py-2.5 dark:bg-[#23262D] ${border}`}
          >
            <Icon className={`mt-0.5 h-4 w-4 shrink-0 ${iconColor}`} />
            <div className="min-w-0 flex-1">
              <div className="text-xs font-semibold text-[#111827] dark:text-[#F3F4F6]">
                {t.title}
              </div>
              {t.detail && (
                <div className="mt-0.5 break-words text-[11px] leading-relaxed text-[#6B7280] dark:text-[#9CA3AF]">
                  {t.detail}
                </div>
              )}
            </div>
            <button
              type="button"
              onClick={() => dismiss(t.id)}
              className="shrink-0 text-[#6B7280] hover:text-[#111827] dark:text-[#9CA3AF] dark:hover:text-[#F3F4F6]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
};
