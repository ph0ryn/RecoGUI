import { type ModelState } from "../../shared/types";

export function modelKey(model: {
  repoId: string;
  revision: string;
  fileName?: string | null;
}): string {
  return [model.repoId, model.revision, model.fileName ?? ""].join("\n");
}

export function modelStatusText(model: ModelState): string {
  const labels: Record<ModelState["status"], string> = {
    checking: "モデルを確認しています。",
    error: "モデルを確認できませんでした。",
    ready: "利用可能",
    unavailable: "選択したモデルがHFキャッシュにありません。",
    unselected: "音声認識モデルが選択されていません。",
  };

  return labels[model.status];
}
