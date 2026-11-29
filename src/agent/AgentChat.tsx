import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useTranslation } from "react-i18next";
import "./AgentChat.css";

type Role = "user" | "assistant";

interface Line {
  role: Role;
  text: string;
}

export default function AgentChat() {
  const { t } = useTranslation();
  const [lines, setLines] = useState<Line[]>([]);
  const [status, setStatus] = useState("");
  const bottom = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const stops: Array<() => void> = [];
    let alive = true;
    listen<string>("agent-user", (event) => {
      setLines((current) => [
        ...current,
        { role: "user", text: event.payload },
      ]);
      setStatus(t("agent.working"));
    }).then((stop) => {
      if (alive) stops.push(stop);
      else stop();
    });
    listen<string>("agent-assistant", (event) => {
      setLines((current) => [
        ...current,
        { role: "assistant", text: event.payload },
      ]);
      setStatus("");
    }).then((stop) => {
      if (alive) stops.push(stop);
      else stop();
    });
    listen<string>("agent-status", (event) => {
      setStatus(event.payload);
    }).then((stop) => {
      if (alive) stops.push(stop);
      else stop();
    });
    return () => {
      alive = false;
      stops.forEach((stop) => stop());
    };
  }, [t]);

  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "end" });
  }, [lines, status]);

  return (
    <section className="agent">
      <header className="agent-bar">
        <strong>{t("agent.title")}</strong>
        <button type="button" onClick={() => getCurrentWindow().close()}>
          {t("agent.close")}
        </button>
      </header>
      <div className="agent-log">
        {lines.length === 0 && <p className="agent-hint">{t("agent.hint")}</p>}
        {lines.map((line, index) => (
          <article key={index} className={`agent-${line.role}`}>
            <span>
              {line.role === "user" ? t("agent.you") : t("agent.assistant")}
            </span>
            <p>{line.text}</p>
          </article>
        ))}
        {status && <p className="agent-status">{status}</p>}
        <div ref={bottom} />
      </div>
    </section>
  );
}
