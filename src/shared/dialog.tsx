/* oxlint-disable no-ternary, no-nested-ternary */
import { type KeyboardEvent, useEffect, useRef } from "react";

export function DialogFrame({
  children,
  onClose,
  title,
  titleId,
}: {
  children: React.ReactNode;
  onClose: () => void;
  title: string;
  titleId: string;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialogElement = dialogRef.current;

    dialogElement?.showModal();
    dialogElement?.querySelector<HTMLElement>("[autofocus]")?.focus();

    return () => dialogElement?.close();
  }, []);

  function moveActionFocus(event: KeyboardEvent<HTMLDialogElement>): void {
    if (!["ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp"].includes(event.key)) {
      return;
    }

    if (
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey ||
      event.nativeEvent.isComposing
    ) {
      return;
    }

    if (
      event.target instanceof HTMLElement &&
      event.target.closest("input, select, textarea, [contenteditable='true']")
    ) {
      return;
    }

    const buttons = [
      ...(event.currentTarget.querySelector(".dialog-actions")?.querySelectorAll("button") ?? []),
    ].filter(
      (button): button is HTMLButtonElement =>
        button instanceof HTMLButtonElement && !button.disabled,
    );

    if (!buttons.length) {
      return;
    }

    event.preventDefault();
    const currentIndex = buttons.findIndex((button) => button === document.activeElement);
    const offset = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : -1;
    const nextIndex =
      currentIndex < 0
        ? offset > 0
          ? 0
          : buttons.length - 1
        : (currentIndex + offset + buttons.length) % buttons.length;

    buttons[nextIndex]?.focus();
  }

  return (
    <dialog
      aria-labelledby={titleId}
      className="dialog"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onKeyDownCapture={moveActionFocus}
      ref={dialogRef}
    >
      <div className="dialog-title">
        <h2 id={titleId}>{title}</h2>
        <button
          aria-label="閉じる"
          className="icon-button"
          onClick={onClose}
          title="閉じる"
          type="button"
        >
          ×
        </button>
      </div>
      {children}
    </dialog>
  );
}

export function DialogActions({ children }: { children: React.ReactNode }) {
  return <div className="dialog-actions">{children}</div>;
}
