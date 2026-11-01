import { DialogActions, DialogFrame } from "../../shared/dialog";

export function CloseConfirmationDialog({
  disabled,
  onCancel,
  onStopAndQuit,
}: {
  disabled: boolean;
  onCancel: () => void;
  onStopAndQuit: () => void;
}) {
  return (
    <DialogFrame onClose={onCancel} title="録音を停止して終了しますか？" titleId="close-title">
      <p>処理中の文字起こしがあります。Stopと同じ手順で保存を完了してから終了します。</p>
      <p className="dialog-warning">保存済みの文字起こしは履歴に残ります。</p>
      <DialogActions>
        <button autoFocus className="secondary-button" onClick={onCancel} type="button">
          アプリに戻る
        </button>
        <button
          className="primary-button"
          disabled={disabled}
          onClick={onStopAndQuit}
          type="button"
        >
          停止して終了
        </button>
      </DialogActions>
    </DialogFrame>
  );
}

export function ForceCloseDialog({
  disabled,
  error,
  onCancel,
  onForceQuit,
}: {
  disabled: boolean;
  error?: string;
  onCancel: () => void;
  onForceQuit: () => void;
}) {
  return (
    <DialogFrame onClose={onCancel} title="正常に停止できませんでした" titleId="force-close-title">
      <div className="warning-icon" aria-hidden="true">
        !
      </div>
      <p>{error ?? "エンジンから停止完了の応答がありません。"}</p>
      <p className="dialog-warning">
        強制終了すると、未処理の音声は失われます。すでに保存された部分は次回起動時に履歴へ残ります。
      </p>
      <DialogActions>
        <button autoFocus className="secondary-button" onClick={onCancel} type="button">
          アプリに戻る
        </button>
        <button className="danger-button" disabled={disabled} onClick={onForceQuit} type="button">
          強制終了
        </button>
      </DialogActions>
    </DialogFrame>
  );
}
