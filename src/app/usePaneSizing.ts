/* oxlint-disable no-ternary */
import {
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";

export function usePaneSizing() {
  const [paneWidth, setPaneWidth] = useState(320);

  function resizePane(event: ReactPointerEvent<HTMLDivElement>): void {
    event.currentTarget.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = paneWidth;

    function move(pointerEvent: PointerEvent): void {
      setPaneWidth(Math.max(280, Math.min(420, startWidth + pointerEvent.clientX - startX)));
    }

    function stop(): void {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
    }

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
  }

  function resizePaneWithKeyboard(event: KeyboardEvent<HTMLDivElement>): void {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
      return;
    }

    event.preventDefault();

    setPaneWidth((current) =>
      Math.max(280, Math.min(420, current + (event.key === "ArrowRight" ? 10 : -10))),
    );
  }

  const appStyle = { "--history-width": `${paneWidth}px` } as CSSProperties;

  return { appStyle, paneWidth, resizePane, resizePaneWithKeyboard };
}
