// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vite-plus/test";

const tauriMocks = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: tauriMocks.invoke }));

beforeEach(() => {
  vi.resetModules();
  tauriMocks.invoke.mockReset();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
});

describe("gateway selection", () => {
  it("uses the demo adapter in a browser without invoking native commands", async () => {
    const { recoBridge } = await import("./recoGateway");

    await expect(recoBridge.listAudioInputs()).resolves.toHaveLength(2);
    expect(tauriMocks.invoke).not.toHaveBeenCalled();
  });

  it("selects native once and never switches to demo data after a native failure", async () => {
    Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
    const { recoBridge } = await import("./recoGateway");

    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    tauriMocks.invoke.mockRejectedValueOnce(new Error("native input failure"));
    await expect(recoBridge.listAudioInputs()).rejects.toThrow("native input failure");
    tauriMocks.invoke.mockResolvedValueOnce([]);
    await expect(recoBridge.listAudioInputs()).resolves.toEqual([]);
    expect(tauriMocks.invoke).toHaveBeenCalledTimes(2);
  });
});
