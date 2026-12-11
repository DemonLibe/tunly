import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, AppState, errorText, looksImportable, UNTRUSTED_CERT } from "./api";
import { Connections } from "./components/Connections";
import { Home } from "./components/Home";
import { Import } from "./components/Import";
import { Routing } from "./components/Routing";
import { Settings } from "./components/Settings";
import { ConnectionsIcon, GearIcon, HomeIcon, PlusIcon, RouteIcon } from "./icons";
import { applyTheme } from "./theme";

type Tab = "home" | "import" | "routing" | "connections" | "settings";

const TABS = [
  { id: "home", label: "VPN", icon: HomeIcon },
  { id: "import", label: "Добавить", icon: PlusIcon },
  { id: "routing", label: "Маршруты", icon: RouteIcon },
  { id: "connections", label: "Соединения", icon: ConnectionsIcon },
  { id: "settings", label: "Настройки", icon: GearIcon },
] as const;

export type Notice = { kind: "error" | "info"; text: string } | null;
/** Если действие вернуло `false`, сообщение об успехе не показывается. */
export type Run = (action: () => Promise<unknown>, success?: string) => Promise<void>;

export default function App() {
  const [state, setState] = useState<AppState | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("home");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [connectedSince, setConnectedSince] = useState<number | null>(null);
  // Текст, с которым открывается вкладка «Добавить» (например, подписка,
  // для которой нужно подтвердить сертификат).
  const [importDraft, setImportDraft] = useState("");
  const noticeTimer = useRef<number>();

  const refresh = useCallback(async () => {
    const s = await api.getState();
    setState(s);
    applyTheme(s.settings.theme);
    setConnectedSince((prev) => (s.connected ? (prev ?? Date.now()) : null));
  }, []);

  const show = useCallback((n: Notice) => {
    setNotice(n);
    window.clearTimeout(noticeTimer.current);
    // Успехи скрываем сами, ошибки — по клику, чтобы успеть прочитать.
    if (n?.kind === "info") noticeTimer.current = window.setTimeout(() => setNotice(null), 3000);
  }, []);

  const startupNotice = useCallback(async () => {
    const text = await api.takeStartupNotice();
    if (text) show({ kind: "error", text });
  }, [show]);

  const load = useCallback(() => {
    setLoadError(null);
    refresh()
      .then(startupNotice, (e) => setLoadError(errorText(e)))
      .catch((e) => show({ kind: "error", text: errorText(e) }));
  }, [refresh, show, startupNotice]);

  useEffect(() => {
    load();
    const unlisteners = [
      // Состояние меняется и из трея, и при автопереподключении.
      listen<boolean>("core-state", () => refresh()),
      listen("state-changed", () => refresh()),
      listen("notice-pending", startupNotice),
      listen<number>("core-reconnecting", (e) =>
        show({ kind: "info", text: `Соединение прервалось — переподключаюсь (попытка ${e.payload} из 3)…` }),
      ),
      listen<boolean>("core-failed", (e) =>
        show({
          kind: "error",
          text: e.payload
            ? "Не удалось восстановить соединение. Интернет заблокирован (kill switch): нажмите кнопку, чтобы подключиться снова, или «Разблокировать интернет»."
            : "Не удалось восстановить соединение. Подробности — в журнале (Настройки).",
        }),
      ),
      listen<string>("notice", (e) => show({ kind: "error", text: e.payload })),
    ];
    return () => {
      unlisteners.forEach((u) => u.then((f) => f()));
    };
  }, [load, refresh, show, startupNotice]);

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

  /** Импорт без похода на вкладку «Добавить»: вставка из буфера, Ctrl+V. */
  const quickImport = useCallback(
    (text: string) =>
      run(async () => {
        let report;
        try {
          report = await api.importText(text);
        } catch (e) {
          if (!errorText(e).startsWith(UNTRUSTED_CERT)) throw e;
          // Сертификат подписки нужно подтвердить — это делается на вкладке «Добавить».
          setImportDraft(text);
          setTab("import");
          return false;
        }
        setTab("home");
        if (report.errors.length) {
          throw `Добавлено серверов: ${report.added}. Пропущено:\n• ${report.errors.slice(0, 5).join("\n• ")}`;
        }
        if (report.added === 0) throw "Эти серверы уже есть в списке.";
      }, "Серверы добавлены"),
    [run],
  );

  const pasteFromClipboard = useCallback(async () => {
    const text = await api.readClipboard().catch(() => "");
    if (!looksImportable(text)) {
      show({
        kind: "error",
        text: "В буфере обмена нет ссылки на сервер или подписку. Скопируйте ссылку (vless://, https://…) и попробуйте снова.",
      });
      return;
    }
    await quickImport(text);
  }, [quickImport, show]);

  // Ctrl+V в любом месте окна, кроме полей ввода, сразу добавляет серверы.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.closest("textarea, input")) return;
      const text = e.clipboardData?.getData("text") ?? "";
      if (!looksImportable(text)) return;
      e.preventDefault();
      quickImport(text);
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [quickImport]);

  if (!state) {
    return (
      <main className="splash">
        <div className="content">
          {loadError !== null ? (
            <>
              <div className="alert error" role="alert">
                Не удалось загрузить состояние Tunly. {loadError}
              </div>
              <button onClick={load}>Повторить</button>
            </>
          ) : (
            <p className="muted" role="status">Загрузка Tunly…</p>
          )}
        </div>
      </main>
    );
  }

  return (
    <div className="app">
      <header className="header">
        <div className="brand">
          <img src="/logo.svg" alt="" width={34} height={34} />
          Tunly
        </div>
        <div className={`pill ${state.connected ? "on" : ""} ${state.blocked ? "blocked" : ""}`}>
          <span className="pill-dot" />
          {state.connected ? (state.proxyOnly ? "Прокси включён" : "Подключено") : state.blocked ? "Заблокировано" : "Отключено"}
        </div>
      </header>

      <nav className="navigation" aria-label="Разделы Tunly">
        {TABS.map(({ id, label, icon: TabIcon }) => (
          <button
            key={id}
            className={tab === id ? "active" : ""}
            aria-current={tab === id ? "page" : undefined}
            onClick={() => setTab(id)}
          >
            <TabIcon size={22} />
            <span>{label}</span>
          </button>
        ))}
      </nav>

      {notice && (
        <div className={`toast ${notice.kind}`} onClick={() => setNotice(null)} role="status" title="Нажмите, чтобы скрыть">
          {notice.text}
        </div>
      )}

      <main className="content" key={tab}>
        {tab === "home" && (
          <Home
            state={state}
            busy={busy}
            run={run}
            notify={(text) => show({ kind: "info", text })}
            connectedSince={connectedSince}
            reconnectIfNeeded={reconnectIfNeeded}
            goImport={() => setTab("import")}
            onPaste={pasteFromClipboard}
          />
        )}
        {tab === "import" && (
          <Import
            busy={busy}
            run={run}
            initialText={importDraft}
            onDone={() => {
              setImportDraft("");
              setTab("home");
            }}
          />
        )}
        {tab === "routing" && <Routing state={state} busy={busy} run={run} reconnectIfNeeded={reconnectIfNeeded} />}
        {tab === "connections" && <Connections connected={state.connected} />}
        {tab === "settings" && (
          <Settings state={state} run={run} reconnectIfNeeded={reconnectIfNeeded} />
        )}
      </main>
    </div>
  );
}
