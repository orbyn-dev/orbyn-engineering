import { forwardRef, type ButtonHTMLAttributes, type JSX, type ReactNode } from "react";

export type NativeButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type NativeButtonSize = "sm" | "md" | "lg";

export interface NativeButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type"> {
  variant?: NativeButtonVariant;
  size?: NativeButtonSize;
  icon?: ReactNode;
  busy?: boolean;
  /** Keep the button focusable (using `aria-disabled` instead of native `disabled`) while `busy` is true. */
  focusableWhenBusy?: boolean;
  type?: "button" | "submit" | "reset";
}

export const NativeButton = forwardRef<HTMLButtonElement, NativeButtonProps>(function NativeButton(
  {
    variant = "secondary",
    size = "md",
    icon,
    busy = false,
    focusableWhenBusy = false,
    disabled = false,
    type = "button",
    className,
    children,
    onClick,
    "aria-disabled": ariaDisabled,
    ...rest
  },
  ref,
): JSX.Element {
  const isDisabled = disabled || (busy && !focusableWhenBusy);
  const softDisabled = !isDisabled && ((busy && focusableWhenBusy) || ariaDisabled === true || ariaDisabled === "true");
  const classes = [
    "native-btn",
    `native-btn-${variant}`,
    `native-btn-${size}`,
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <button
      ref={ref}
      type={type}
      className={classes}
      disabled={isDisabled}
      aria-disabled={softDisabled ? true : ariaDisabled}
      aria-busy={busy || undefined}
      data-variant={variant}
      data-size={size}
      data-busy={busy ? "true" : undefined}
      onClick={softDisabled ? (event) => { event.preventDefault(); event.stopPropagation(); } : onClick}
      {...rest}
    >
      {icon !== undefined && icon !== null ? (
        <span className="native-btn-icon" aria-hidden="true">
          {icon}
        </span>
      ) : null}
      {children !== undefined && children !== null ? (
        <span className="native-btn-label">{children}</span>
      ) : null}
    </button>
  );
});
