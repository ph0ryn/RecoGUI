import { demoGateway } from "./demoGateway";
import { nativeGateway } from "./nativeGateway";

import type { RecoGateway } from "./gateway";

function selectGateway(): RecoGateway {
  if ("__TAURI_INTERNALS__" in window) {
    return nativeGateway;
  }

  return demoGateway;
}

// Choose once at the composition boundary. Native failures must never select demo data.
export const recoBridge = selectGateway();
