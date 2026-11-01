/* oxlint-disable no-ternary */
import { DialogFrame } from "../../shared/dialog";
import { type InputKind, type ModelState } from "../../shared/types";
import { liveStartupMessage } from "../sessions/presentation";
import { modelStatusText } from "../settings/modelPresentation";

export function NewSessionDialog({
  fileDisabled,
  starting,
  microphoneDisabled,
  systemAudioDisabled,
  model,
  onClose,
  onOpenSettings,
  onStart,
}: {
  fileDisabled: boolean;
  starting: boolean;
  microphoneDisabled: boolean;
  systemAudioDisabled: boolean;
  model: ModelState;
  onClose: () => void;
  onOpenSettings: () => void;
  onStart: (kind: InputKind) => void;
}) {
  return (
    <DialogFrame onClose={onClose} title="新規文字起こし" titleId="new-session-title">
      {starting && <p role="status">{liveStartupMessage}</p>}
      {model.status !== "ready" ? (
        <div className="model-setup">
          <span aria-hidden="true">◎</span>
          <h3>音声認識モデルを選択</h3>
          <p>{modelStatusText(model)}</p>
          <button className="primary-button" onClick={onOpenSettings} type="button">
            設定を開く
          </button>
        </div>
      ) : (
        <div className="source-options">
          <button disabled={microphoneDisabled} onClick={() => onStart("microphone")} type="button">
            <span aria-hidden="true" className="source-icon">
              ●
            </span>
            <strong>マイクで録音</strong>
            <small>選択した入力から文字起こしします</small>
          </button>
          <button
            disabled={systemAudioDisabled}
            onClick={() => onStart("systemAudio")}
            type="button"
          >
            <span aria-hidden="true" className="source-icon">
              ◉
            </span>
            <strong>デスクトップ音声を録音</strong>
            <small>Macで再生されている音声を文字起こしします</small>
          </button>
          <button disabled={fileDisabled} onClick={() => onStart("file")} type="button">
            <span aria-hidden="true" className="source-icon">
              ♪
            </span>
            <strong>音声ファイルを選択</strong>
            <small>複数選択してキューに追加できます</small>
          </button>
        </div>
      )}
      <p className="privacy-note">
        ライブ入力の元音声は保存しません。確定した文字起こしだけが履歴に残ります。
      </p>
    </DialogFrame>
  );
}
