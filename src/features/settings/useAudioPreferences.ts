/* oxlint-disable no-ternary */
import { useState, useEffect } from "react";

import { recoBridge } from "../../gateways/recoGateway";
import { loadAppPreferences, saveAppPreferences } from "./preferences";

import type { AudioInput } from "../../shared/types";

export function useAudioPreferences(refreshKey: string | null) {
  const [initialPreferences] = useState(loadAppPreferences);
  const [selectedDeviceId, setSelectedDeviceId] = useState(initialPreferences.defaultInputDeviceId);
  const [selectedLanguage, setSelectedLanguage] = useState(
    initialPreferences.transcriptionLanguage,
  );
  const [audioInputs, setAudioInputs] = useState<AudioInput[]>([]);

  useEffect(() => {
    saveAppPreferences({
      defaultInputDeviceId: selectedDeviceId,
      transcriptionLanguage: selectedLanguage,
    });
  }, [selectedDeviceId, selectedLanguage]);

  useEffect(() => {
    void recoBridge.listAudioInputs().then((availableInputs) => {
      setAudioInputs(availableInputs);

      if (selectedDeviceId && !availableInputs.some(({ id }) => id === selectedDeviceId)) {
        setSelectedDeviceId("");
      }
    });
  }, [refreshKey, selectedDeviceId]);

  const selectedAudioInput = selectedDeviceId
    ? audioInputs.find(({ id }) => id === selectedDeviceId)
    : audioInputs.find(({ isDefault }) => isDefault);
  const selectedAudioInputLabel = selectedAudioInput
    ? `${selectedAudioInput.name}${selectedAudioInput.isDefault ? " (システム既定)" : ""}`
    : "入力デバイスなし";

  return {
    audioInputs,
    selectedAudioInputLabel,
    selectedDeviceId,
    selectedLanguage,
    setSelectedDeviceId,
    setSelectedLanguage,
  };
}
