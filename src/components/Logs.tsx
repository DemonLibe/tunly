import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../api";
import type { Run } from "../App";
import { CopyIcon } from "../icons";

const MAX_LINES = 500;

/** Сообщения sing-box. Нужен для разбора проблем: журнал можно скопировать и отправить. */
export function Logs({ run }: { run: Run }) {
  const [lines, setLines] = useState<string[]>([]);
  const box = useRef<HTMLPreElement>(null);

  useEffect(() => {
    api.getLogs().then(setLines);
    const unlisten = listen<string>("core-log", (e) => setLines((prev) => [...prev, e.payload].slice(-MAX_LINES)));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  // Прокручиваем сам журнал, а не страницу настроек.
  useEffect(() => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [lines]);

  if (lines.length === 0) {
    return <p className="muted small">Журнал пуст. Сообщения появятся после подключения.</p>;
  }
  return (
    <div className="logs">
      <button onClick={() => run(() => api.writeClipboard(lines.join("\n")), "Журнал скопирован")}>
        <CopyIcon size={16} />
        Скопировать журнал
      </button>
      <pre ref={box}>
        {lines.map((l, i) => (
          <div key={i} className={/ERROR|FATAL/.test(l) ? "err" : /WARN/.test(l) ? "warn" : ""}>
            {l}
          </div>
        ))}
      </pre>
    </div>
  );
}
