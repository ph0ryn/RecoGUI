import { getCurrentWindow } from "@tauri-apps/api/window";
import { type MouseEvent as ReactMouseEvent } from "react";

export function handleWindowDrag(event: ReactMouseEvent<HTMLElement>): void {
  if (event.button !== 0) {
    return;
  }

  const target = event.target as HTMLElement;

  if (
    target.closest(
      "button, input, select, textarea, a, summary, label, [role='button'], [contenteditable='true']",
    )
  ) {
    return;
  }

  void getCurrentWindow().startDragging();
}
