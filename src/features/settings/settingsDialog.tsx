/* oxlint-disable no-ternary */
import { useEffect, useState } from "react";

import packageMetadata from "../../../package.json";
import { recoBridge } from "../../gateways/recoGateway";
import { DialogActions, DialogFrame } from "../../shared/dialog";
import { messageFromUnknownError } from "../../shared/errorMessage";
import { type AudioInput, type CachedModelRevision, type ModelState } from "../../shared/types";
import { modelKey, modelStatusText } from "./modelPresentation";

export function SettingsDialog({
  audioInputs,
  deviceId,
  disabled,
  language,
  model,
  onClose,
  onDeviceChange,
  onLanguageChange,
  onModelChange,
}: {
  audioInputs: AudioInput[];
  deviceId: string;
  disabled: boolean;
  language: string | null;
  model: ModelState;
  onClose: () => void;
  onDeviceChange: (deviceId: string) => void;
  onLanguageChange: (language: string | null) => void;
  onModelChange: (model: ModelState) => void;
}) {
  const [models, setModels] = useState<CachedModelRevision[]>([]);
  const [modelListError, setModelListError] = useState<string>();
  const [isModelWorking, setIsModelWorking] = useState(false);

  async function reloadModels(): Promise<void> {
    setIsModelWorking(true);
    setModelListError(undefined);

    try {
      const result = await recoBridge.listModels();

      setModels(result.models);
      onModelChange(result.state);
    } catch (error) {
      setModelListError(messageFromUnknownError(error, "モデル一覧を取得できませんでした。"));
    } finally {
      setIsModelWorking(false);
    }
  }

  useEffect(() => {
    void reloadModels();
  }, []);

  async function selectModel(value: string): Promise<void> {
    const selected = models.find((candidate) => modelKey(candidate) === value);

    if (!selected) {
      return;
    }

    setIsModelWorking(true);
    setModelListError(undefined);

    try {
      const reference = {
        fileName: selected.fileName,
        repoId: selected.repoId,
        revision: selected.revision,
      };

      onModelChange(await recoBridge.selectModel(reference));
    } catch (error) {
      setModelListError(messageFromUnknownError(error, "モデルを選択できませんでした。"));
      onModelChange(await recoBridge.getModelState());
    } finally {
      setIsModelWorking(false);
    }
  }

  const selectedModel = models.find(
    (candidate) => model.selected !== null && modelKey(candidate) === modelKey(model.selected),
  );
  const supportedLanguages = selectedModel?.supportedLanguages ?? [];

  useEffect(() => {
    if (language !== null && selectedModel && !supportedLanguages.includes(language)) {
      onLanguageChange(null);
    }
  }, [language, onLanguageChange, selectedModel, supportedLanguages]);

  return (
    <DialogFrame onClose={onClose} title="設定" titleId="settings-title">
      <div className="settings-section">
        <h3>音声入力</h3>
        <label>
          使用するマイク
          <select onChange={(event) => onDeviceChange(event.target.value)} value={deviceId}>
            <option value="">システムの既定</option>
            {audioInputs.map((input) => (
              <option key={input.id} value={input.id}>
                {input.name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <div className="settings-section">
        <h3>音声認識モデル</h3>
        <div className="model-picker">
          <div className="model-picker-control">
            <label>
              <span>使用するモデル</span>
              <select
                disabled={disabled || isModelWorking}
                onChange={(event) => void selectModel(event.target.value)}
                value={model.selected ? modelKey(model.selected) : ""}
              >
                <option disabled value="">
                  モデルを選択…
                </option>
                {model.selected && !selectedModel && (
                  <option value={modelKey(model.selected)}>
                    {model.selected.repoId} — {model.selected.fileName} —{" "}
                    {model.selected.revision.slice(0, 8)} — 利用不可
                  </option>
                )}
                {models.map((candidate) => (
                  <option key={modelKey(candidate)} value={modelKey(candidate)}>
                    {candidate.repoId} — {candidate.fileName} — {candidate.revision.slice(0, 8)} —{" "}
                    {candidate.size}
                  </option>
                ))}
              </select>
            </label>
            <button
              className="secondary-button model-refresh-button"
              disabled={disabled || isModelWorking}
              onClick={() => void reloadModels()}
              type="button"
            >
              <span aria-hidden="true">↻</span>
              {isModelWorking ? "確認中…" : "再読み込み"}
            </button>
          </div>
          <div className="model-picker-meta">
            <span className={`model-status model-status-${model.status}`}>
              <span className={`model-dot model-${model.status}`} />
              {modelStatusText(model)}
            </span>
          </div>
        </div>
        <label>
          入力音声の言語
          <select
            disabled={disabled || !selectedModel}
            onChange={(event) => onLanguageChange(event.target.value || null)}
            value={language ?? ""}
          >
            <option value="">自動</option>
            {supportedLanguages.map((supportedLanguage) => (
              <option key={supportedLanguage} value={supportedLanguage}>
                {supportedLanguage}
              </option>
            ))}
          </select>
        </label>
        {disabled && <p>処理中はモデルを変更できません。</p>}
        {(model.errorMessage || modelListError) && (
          <p role="alert">{model.errorMessage ?? modelListError}</p>
        )}
      </div>
      <div className="settings-section about">
        <h3>このアプリについて</h3>
        <dl>
          <div>
            <dt>RecoGUI</dt>
            <dd>{packageMetadata.version}</dd>
          </div>
        </dl>
      </div>
      <DialogActions>
        <button className="primary-button" onClick={onClose} type="button">
          完了
        </button>
      </DialogActions>
    </DialogFrame>
  );
}
