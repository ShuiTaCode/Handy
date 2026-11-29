import { useEffect, useState, type FC } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { SettingsGroup } from "../ui/SettingsGroup";
import { Input } from "../ui/Input";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

export const AgentRouteSettings: FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const enabled = getSetting("agent_enabled") ?? false;
  const storedUrl = getSetting("agent_base_url") ?? "";
  const storedModel = getSetting("agent_model") ?? "";
  const [baseUrl, setBaseUrl] = useState(storedUrl);
  const [model, setModel] = useState(storedModel);
  const [keyDraft, setKeyDraft] = useState("");
  const [keySaved, setKeySaved] = useState(false);

  useEffect(() => {
    setBaseUrl(storedUrl);
  }, [storedUrl]);

  useEffect(() => {
    setModel(storedModel);
  }, [storedModel]);

  useEffect(() => {
    commands.agentApiKeyConfigured().then(setKeySaved).catch(() => setKeySaved(false));
  }, []);

  const saveKey = async () => {
    if (!keyDraft.trim()) return;
    const result = await commands.setAgentApiKey(keyDraft);
    if (result.status === "ok") {
      setKeyDraft("");
      setKeySaved(true);
    }
  };

  return (
    <SettingsGroup
      title={t("settings.advanced.agent.title")}
      description={t("settings.advanced.agent.description")}
    >
      <ToggleSwitch
        checked={enabled}
        onChange={(value) => updateSetting("agent_enabled", value)}
        isUpdating={isUpdating("agent_enabled")}
        label={t("settings.advanced.agent.enabled")}
        description={t("settings.advanced.agent.enabledDescription")}
        descriptionMode="tooltip"
        grouped
      />
      <label className="flex items-center justify-between gap-4 px-4 py-3">
        <span className="text-sm">{t("settings.advanced.agent.baseUrl")}</span>
        <Input
          variant="compact"
          value={baseUrl}
          onChange={(event) => setBaseUrl(event.target.value)}
          onBlur={() => updateSetting("agent_base_url", baseUrl.trim())}
          placeholder="http://127.0.0.1:20128/v1"
          className="w-72 font-normal"
        />
      </label>
      <label className="flex items-center justify-between gap-4 px-4 py-3">
        <span className="text-sm">{t("settings.advanced.agent.model")}</span>
        <Input
          variant="compact"
          value={model}
          onChange={(event) => setModel(event.target.value)}
          onBlur={() => updateSetting("agent_model", model.trim())}
          placeholder="provider/model"
          className="w-72 font-normal"
        />
      </label>
      <label className="flex items-center justify-between gap-4 px-4 py-3">
        <span className="text-sm">
          {t("settings.advanced.agent.apiKey")}
          <span className="block text-xs text-ink-3 font-normal">
            {keySaved
              ? t("settings.advanced.agent.apiKeySaved")
              : t("settings.advanced.agent.apiKeyMissing")}
          </span>
        </span>
        <Input
          variant="compact"
          type="password"
          value={keyDraft}
          onChange={(event) => setKeyDraft(event.target.value)}
          onBlur={() => {
            void saveKey();
          }}
          placeholder={keySaved ? "••••••••" : ""}
          className="w-72 font-normal"
          autoComplete="off"
        />
      </label>
    </SettingsGroup>
  );
};
