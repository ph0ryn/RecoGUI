/* oxlint-disable no-ternary */
import { useState } from "react";

import { type SessionEntity } from "../../sessionState";
import { DialogActions, DialogFrame } from "../../shared/dialog";
import { deletableStatuses } from "./policies";

export function RenameDialog({
  disabled,
  onClose,
  onConfirm,
  session,
}: {
  disabled: boolean;
  onClose: () => void;
  onConfirm: (title: string) => void;
  session: SessionEntity;
}) {
  const [title, setTitle] = useState(session.title);
  const normalized = title.trim();

  return (
    <DialogFrame onClose={onClose} title="名前を変更" titleId="rename-title">
      <form
        className="rename-form"
        onSubmit={(event) => {
          event.preventDefault();

          if (normalized) {
            onConfirm(normalized);
          }
        }}
      >
        <label>
          <span>名前</span>
          <input
            autoFocus
            maxLength={200}
            onChange={(event) => setTitle(event.target.value)}
            onFocus={(event) => event.currentTarget.select()}
            value={title}
          />
        </label>
        <DialogActions>
          <button className="secondary-button" onClick={onClose} type="button">
            キャンセル
          </button>
          <button className="primary-button" disabled={disabled || !normalized} type="submit">
            変更
          </button>
        </DialogActions>
      </form>
    </DialogFrame>
  );
}

export function DeleteDialog({
  disabled,
  onClose,
  onConfirm,
  sessions,
}: {
  disabled: boolean;
  sessions: SessionEntity[];
  onClose: () => void;
  onConfirm: () => void;
}) {
  const hasActive = sessions.some(({ status }) => !deletableStatuses.includes(status));

  return (
    <DialogFrame onClose={onClose} title="文字起こしを完全に削除" titleId="delete-title">
      <div className="warning-icon" aria-hidden="true">
        !
      </div>
      <p>
        {sessions.length === 1 ? (
          <>
            「<strong>{sessions[0]?.title}</strong>」を完全に削除します。
          </>
        ) : (
          <>
            <strong>{sessions.length}件</strong>の文字起こしを完全に削除します。
          </>
        )}
      </p>
      <p className="dialog-warning">
        この操作は取り消せません。既にExportしたファイルと元の音声ファイルは削除されません。
      </p>
      {hasActive && (
        <p className="inline-error" role="alert">
          処理中のセッションは削除できません。
        </p>
      )}
      <DialogActions>
        <button autoFocus className="secondary-button" onClick={onClose} type="button">
          キャンセル
        </button>
        <button
          className="danger-button"
          disabled={disabled || hasActive}
          onClick={onConfirm}
          type="button"
        >
          完全に削除
        </button>
      </DialogActions>
    </DialogFrame>
  );
}
