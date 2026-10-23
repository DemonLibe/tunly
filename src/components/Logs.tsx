import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../api";

const MAX_LINES = 500;

export function Logs() {
  const [lines, setLines] = useState<string[]>([]);
  const bottom = useRef<HTMLDivElement>(null);

  useEffect(() => {
    api.getLogs().then(setLines);
    const unlisten = listen<string>("core-log", (e) => setLines((prev) => [...prev, e.payload].slice(-MAX_LINES)));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => bottom.current?.scrollIntoView({ block: "end" }), [lines]);

  return (
    <div className="logs">
      <h2 className="page-title">Журнал</h2>
      {lines.length === 0 ? (
        <p className="muted">Журнал пуст. Здесь появятся сообщения sing-box после подключения.</p>
      ) : (
        <pre>
          {lines.map((l, i) => (
            <div key={i} className={/ERROR|FATAL/.test(l) ? "err" : /WARN/.test(l) ? "warn" : ""}>
              {l}
            </div>
          ))}
        </pre>
      )}
      <div ref={bottom} />
    </div>
  );
}
