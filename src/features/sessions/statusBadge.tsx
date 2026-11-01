/* oxlint-disable no-ternary, no-nested-ternary */
import { type SessionStatus } from "../../shared/types";
import { statusLabels } from "./presentation";

export function StatusBadge({ status }: { status: SessionStatus }) {
  return (
    <span className={`status-badge status-${status}`}>
      <span aria-hidden="true" className="status-symbol">
        {status === "running"
          ? "●"
          : status === "completed"
            ? "✓"
            : status === "failed" || status === "abandoned"
              ? "!"
              : "■"}
      </span>
      {statusLabels[status]}
    </span>
  );
}
