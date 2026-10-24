import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, AppState, errorText } from "./api";
import { Home } from "./components/Home";
import { Import } from "./components/Import";
import { Routing } from "./components/Routing";
import { Logs } from "./components/Logs";
import { HomeIcon, LogIcon, PlusIcon, RouteIcon } from "./icons";

type Tab = "home" | "import" | "routing" | "logs";

const TABS = [
  { id: "home", label: "VPN", icon: HomeIcon },
  { id: "import", label: "Добавить", icon: PlusIcon },
  { id: "routing", label: "Маршруты", icon: RouteIcon },
  { id: "logs", label: "Журнал", icon: LogIcon },
] as const;

export type Notice = { kind: "error" | "info"; text: string } | null;
/** Если действие вернуло `false`, сообщение об успехе не показывается. */
export type Run = (action: () => Promise<unknown>, success?: string) => Promise<void>;

export default function App() {
  const [state, setState] = useState<AppState | null>(null);
  const [tab, setTab] = useState<Tab>("home");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [connectedSince, setConnectedSince] = useState<number | null>(null);
  const noticeTimer = useRef<number>();

  const refresh = useCallback(async () => {
    const s = await api.getState();
    setState(s);
    setConnectedSince((prev) => (s.connected ? (prev ?? Date.now()) : null));
  }, []);

  const show = useCallback((n: Notice) => {
    setNotice(n);
    window.clearTimeout(noticeTimer.current);
    // Успехи скрываем сами, ошибки — по клику, чтобы успеть прочитать.
    if (n?.kind === "info") noticeTimer.current = window.setTimeout(() => setNotice(null), 3000);
  }, []);

  useEffect(() => {
    refresh().catch((e) => show({ kind: "error", text: errorText(e) }));
    const unlisteners = [
      // Состояние меняется и из трея, и при автопереподключении.
      listen<boolean>("core-state", () => refresh()),
      listen("state-changed", () => refresh()),
      listen<number>("core-reconnecting", (e) =>
        show({ kind: "info", text: `Соединение прервалось — переподключаюсь (попытка ${e.payload} из 3)…` }),
      ),
      listen("core-failed", () =>
        show({ kind: "error", text: "Не удалось восстановить соединение. Подробности — в журнале." }),
      ),
      listen<string>("notice", (e) => show({ kind: "error", text: e.payload })),
    ];
    return () => {
      unlisteners.forEach((u) => u.then((f) => f()));
    };
  }, [refresh, show]);

  /** Выполняет действие, показывает ошибку и перечитывает состояние. */
  const run = useCallback<Run>(
    async (action, success) => {
      setBusy(true);
      setNotice(null);
      try {
        const result = await action();
        if (success && result !== false) show({ kind: "info", text: success });
      } catch (e) {
        show({ kind: "error", text: errorText(e) });
      } finally {
        await refresh().catch(() => {});
        setBusy(false);
      }
    },
    [refresh, show],
  );

  /** Если VPN включён — переподключиться, чтобы изменения вступили в силу. */
  const reconnectIfNeeded = useCallback(async () => {
    if ((await api.getState()).connected) await api.connect();
  }, []);

  if (!state) return <div className="splash" />;

  return (
    <div className={`app ${state.connected ? "is-on" : ""}`}>
      <div className="backdrop" aria-hidden />

      <header className="header">
        <div className="brand">
          <img src="/logo.svg" alt="" width={26} height={26} />
          Tunly
        </div>
        <div className={`pill ${state.connected ? "on" : ""}`}>
          <span className="pill-dot" />
          {state.connected ? "Защищено" : "Отключено"}
        </div>
      </header>

      {notice && (
        <div className={`toast ${notice.kind}`} onClick={() => setNotice(null)} role="status">
          {notice.text}
        </div>
      )}

      <main className="content" key={tab}>
        {tab === "home" && (
          <Home
            state={state}
            busy={busy}
            run={run}
            connectedSince={connectedSince}
            reconnectIfNeeded={reconnectIfNeeded}
            goImport={() => setTab("import")}
          />
        )}
        {tab === "import" && <Import busy={busy} run={run} onDone={() => setTab("home")} />}
        {tab === "routing" && <Routing state={state} busy={busy} run={run} reconnectIfNeeded={reconnectIfNeeded} />}
        {tab === "logs" && <Logs />}
      </main>

      <nav className="tabbar">
        {TABS.map(({ id, label, icon: TabIcon }) => (
          <button key={id} className={tab === id ? "active" : ""} onClick={() => setTab(id)}>
            <TabIcon size={22} />
            <span>{label}</span>
          </button>
        ))}
      </nav>
    </div>
  );
}
