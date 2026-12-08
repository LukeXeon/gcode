import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, Loader2, X } from "lucide-react";

import { cn } from "../lib/utils";

type BtnVariant = "primary" | "secondary" | "ghost" | "danger" | "subtle";

export function Button({
  variant = "secondary",
  size = "md",
  className,
  loading,
  children,
  ...rest
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { variant?: BtnVariant; size?: "sm" | "md"; loading?: boolean }) {
  const v: Record<BtnVariant, string> = {
    primary: "bg-accent text-accent-fg hover:brightness-110 border-transparent",
    secondary: "bg-elev text-fg border-line-strong hover:bg-hover",
    ghost: "bg-transparent text-fg border-transparent hover:bg-hover",
    subtle: "bg-sunken text-fg border-transparent hover:bg-active",
    danger: "bg-danger text-white border-transparent hover:brightness-110",
  };
  return (
    <button
      {...rest}
      disabled={rest.disabled || loading}
      className={cn(
        "inline-flex items-center justify-center gap-1.5 rounded-md border font-medium transition-[background,filter] disabled:opacity-50 disabled:pointer-events-none whitespace-nowrap",
        size === "sm" ? "h-6 px-2 text-xs" : "h-7.5 px-3 text-[13px]",
        v[variant],
        className,
      )}
    >
      {loading && <Loader2 className="size-3.5 animate-spin" />}
      {children}
    </button>
  );
}

export function IconButton({
  className,
  active,
  label,
  children,
  ...rest
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { active?: boolean; label: string }) {
  return (
    <button
      {...rest}
      title={rest.title ?? label}
      aria-label={label}
      className={cn(
        "inline-flex size-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-hover hover:text-fg disabled:opacity-40 disabled:pointer-events-none",
        active && "bg-active text-fg",
        className,
      )}
    >
      {children}
    </button>
  );
}

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cn("size-3.5 animate-spin text-muted", className)} />;
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="rounded border border-line-strong bg-sunken px-1 font-mono text-[10.5px] leading-4 text-muted">{children}</kbd>
  );
}

export function Pill({ tone = "default", className, children }: { tone?: "default" | "accent" | "ok" | "warn" | "danger"; className?: string; children: ReactNode }) {
  const t = {
    default: "bg-sunken text-muted",
    accent: "bg-accent-soft text-accent",
    ok: "bg-ok-soft text-ok",
    warn: "bg-warn-soft text-warn",
    danger: "bg-danger-soft text-danger",
  }[tone];
  return <span className={cn("inline-flex items-center gap-1 rounded px-1.5 py-px text-[11px] font-medium", t, className)}>{children}</span>;
}

export function Toggle({ checked, onChange, disabled }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative h-4.5 w-8 shrink-0 rounded-full transition-colors disabled:opacity-50",
        checked ? "bg-accent" : "bg-line-strong",
      )}
    >
      <span className={cn("absolute top-0.5 size-3.5 rounded-full bg-white shadow transition-[left]", checked ? "left-4" : "left-0.5")} />
    </button>
  );
}

export function Dialog({
  open,
  onClose,
  title,
  children,
  footer,
  width = 520,
  className,
}: {
  open: boolean;
  onClose: () => void;
  title?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  width?: number;
  className?: string;
}) {
  useEffect(() => {
    if (!open) return;
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", h, true);
    return () => window.removeEventListener("keydown", h, true);
  }, [open, onClose]);
  if (!open) return null;
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-[12vh] backdrop-blur-[1px]" onMouseDown={onClose}>
      <div
        className={cn("flex max-h-[76vh] flex-col overflow-hidden rounded-xl border border-line-strong bg-elev shadow-2xl", className)}
        style={{ width }}
        onMouseDown={(e) => e.stopPropagation()}
        role="dialog"
      >
        {title !== undefined && (
          <div className="flex items-center justify-between border-b border-line px-4 py-2.5">
            <div className="text-[13.5px] font-semibold">{title}</div>
            <IconButton label="关闭" onClick={onClose}>
              <X className="size-4" />
            </IconButton>
          </div>
        )}
        <div className="min-h-0 flex-1 overflow-y-auto">{children}</div>
        {footer && <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-2.5">{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}

export function Confirm({
  open,
  title,
  body,
  confirmText = "确定",
  danger,
  onConfirm,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  body?: ReactNode;
  confirmText?: string;
  danger?: boolean;
  onConfirm: () => void | Promise<void>;
  onClose: () => void;
  children?: ReactNode;
}) {
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={title}
      width={420}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            取消
          </Button>
          <Button
            variant={danger ? "danger" : "primary"}
            loading={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await onConfirm();
                onClose();
              } catch {
                /* toast shown by caller */
              } finally {
                setBusy(false);
              }
            }}
          >
            {confirmText}
          </Button>
        </>
      }
    >
      <div className="space-y-3 px-4 py-3 text-[13px] text-muted">
        {body}
        {children}
      </div>
    </Dialog>
  );
}

/** Anchored popover rendered in a portal; closes on outside click and Escape. */
export function Popover({
  anchor,
  open,
  onClose,
  children,
  align = "start",
  side = "bottom",
  className,
}: {
  anchor: HTMLElement | null;
  open: boolean;
  onClose: () => void;
  children: ReactNode;
  align?: "start" | "end";
  side?: "bottom" | "top";
  className?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  useLayoutEffect(() => {
    if (!open || !anchor) return;
    const r = anchor.getBoundingClientRect();
    const el = ref.current;
    const w = el?.offsetWidth ?? 200;
    const h = el?.offsetHeight ?? 200;
    let left = align === "start" ? r.left : r.right - w;
    left = Math.max(8, Math.min(left, window.innerWidth - w - 8));
    let top = side === "bottom" ? r.bottom + 4 : r.top - h - 4;
    if (side === "bottom" && top + h > window.innerHeight - 8) top = r.top - h - 4;
    if (side === "top" && top < 8) top = r.bottom + 4;
    setPos({ left, top });
  }, [open, anchor, align, side, children]);
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => {
      if (ref.current?.contains(e.target as Node) || anchor?.contains(e.target as Node)) return;
      onClose();
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("mousedown", down);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", key);
    };
  }, [open, anchor, onClose]);
  if (!open) return null;
  return createPortal(
    <div
      ref={ref}
      className={cn("fixed z-50 min-w-44 rounded-lg border border-line-strong bg-elev p-1 shadow-xl", className)}
      style={{ left: pos?.left ?? -9999, top: pos?.top ?? -9999 }}
    >
      {children}
    </div>,
    document.body,
  );
}

export function MenuItem({
  children,
  onClick,
  danger,
  checked,
  hint,
  icon,
  disabled,
}: {
  children: ReactNode;
  onClick: () => void;
  danger?: boolean;
  checked?: boolean;
  hint?: ReactNode;
  icon?: ReactNode;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left text-[13px] hover:bg-hover disabled:opacity-40",
        danger && "text-danger",
      )}
    >
      <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-muted">{checked ? <Check className="size-3.5 text-accent" /> : icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block">{children}</span>
        {hint && <span className="block text-[11.5px] text-subtle">{hint}</span>}
      </span>
    </button>
  );
}

export function MenuSep() {
  return <div className="my-1 h-px bg-line" />;
}

/** Compact dropdown select. */
export function Select<T extends string>({
  value,
  options,
  onChange,
  renderLabel,
  className,
  icon,
  title,
  align = "start",
  side = "bottom",
}: {
  value: T;
  options: { value: T; label: ReactNode; hint?: ReactNode }[];
  onChange: (v: T) => void;
  renderLabel?: (v: T) => ReactNode;
  className?: string;
  icon?: ReactNode;
  title?: string;
  align?: "start" | "end";
  side?: "bottom" | "top";
}) {
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const cur = options.find((o) => o.value === value);
  return (
    <>
      <button
        ref={btn}
        type="button"
        title={title}
        onClick={() => setOpen((o) => !o)}
        className={cn("inline-flex h-6.5 items-center gap-1 rounded-md px-2 text-[12px] text-muted hover:bg-hover hover:text-fg", className)}
      >
        {icon}
        <span className="truncate">{renderLabel ? renderLabel(value) : cur?.label}</span>
        <ChevronDown className="size-3 opacity-60" />
      </button>
      <Popover anchor={btn.current} open={open} onClose={() => setOpen(false)} align={align} side={side}>
        {options.map((o) => (
          <MenuItem
            key={o.value}
            checked={o.value === value}
            hint={o.hint}
            onClick={() => {
              setOpen(false);
              onChange(o.value);
            }}
          >
            {o.label}
          </MenuItem>
        ))}
      </Popover>
    </>
  );
}

export function Tabs<T extends string>({ value, tabs, onChange }: { value: T; tabs: { value: T; label: ReactNode }[]; onChange: (v: T) => void }) {
  return (
    <div className="flex items-center gap-0.5">
      {tabs.map((t) => (
        <button
          key={t.value}
          onClick={() => onChange(t.value)}
          className={cn(
            "rounded-md px-2.5 py-1 text-[12px] font-medium text-muted hover:text-fg",
            t.value === value && "bg-active text-fg",
          )}
        >
          {t.label}
        </button>
      ))}
    </div>
  );
}

export function Field({ label, hint, children }: { label: ReactNode; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex items-start justify-between gap-6 py-2.5">
      <div className="min-w-0">
        <div className="text-[13px]">{label}</div>
        {hint && <div className="mt-0.5 text-[11.5px] text-subtle">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

export function TextInput(props: React.InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      {...props}
      className={cn(
        "h-7.5 w-full rounded-md border border-line-strong bg-bg px-2.5 text-[13px] outline-none placeholder:text-subtle focus:border-accent",
        props.className,
      )}
    />
  );
}
