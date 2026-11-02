import { CSSProperties, ReactNode, useEffect, useState } from "react";
import { api, AppState, describeServer, errorText, formatBytes, Profile, Selection, Stats } from "../api";
import type { Run } from "../App";
import { badgeHue, countryOf } from "../country";
import { BoltIcon, GaugeIcon, GlobeIcon, PowerIcon, RefreshIcon, TrashIcon } from "../icons";

interface Props {
  state: AppState;
  busy: boolean;
  run: Run;
  connectedSince: number | null;
  reconnectIfNeeded: () => Promise<void>;
  goImport: () => void;
}

// Результаты замера живут дольше компонента: экран пересоздаётся при каждой
// смене вкладки, и без этого задержки пропадали бы и мерились заново.
let pingCache: { key: string; pings: Record<string, number | null> } = { key: "", pings: {} };

export function Home({ state, busy, run, connectedSince, reconnectIfNeeded, goImport }: Props) {
  const profilesKey = state.profiles.map((p) => p.id).join(",");
  const [pings, setPings] = useState(pingCache.pings);
  const [pinging, setPinging] = useState(false);
  const [pingError, setPingError] = useState<string | null>(null);

  const measure = async () => {
    setPinging(true);
    setPingError(null);
    try {
      const result = await api.pingAll();
      pingCache = { key: profilesKey, pings: result };
      setPings(result);
    } catch (e) {
      setPingError(errorText(e));
    } finally {
      setPinging(false);
    }
  };

  // Автозамер — только когда изменился список серверов. Работает и при
  // включённом VPN: замер идёт мимо туннеля, напрямую через каждый сервер.
  useEffect(() => {
    if (state.profiles.length > 0 && pingCache.key !== profilesKey) measure();
  }, [profilesKey]);

  const traffic = useTraffic(state.connected);

  const choose = (selection: Selection) =>
    run(async () => {
      await api.select(selection);
      await reconnectIfNeeded();
    });

  const toggle = () => run(() => (state.connected ? api.disconnect() : api.connect()));

  const isSelected = (s: Selection) =>
    s.kind === state.selected.kind &&
    (s.kind === "auto" || (state.selected.kind === "profile" && state.selected.id === s.id));

  if (state.profiles.length === 0) {
    return (
      <div className="empty">
        <div className="empty-art">
          <GlobeIcon size={44} />
        </div>
        <h2>Добавьте первый сервер</h2>
        <p className="muted">
          Вставьте ссылку (VLESS, Trojan, VMess, Shadowsocks, Hysteria2, TUIC, WireGuard), подписку или
          отсканируйте QR-код.
        </p>
        <button className="primary big" onClick={goImport}>
          Добавить сервер
        </button>
      </div>
    );
  }

  const selectedProfile =
    state.selected.kind === "profile"
      ? state.profiles.find((p) => state.selected.kind === "profile" && p.id === state.selected.id)
      : undefined;

  const groups: { title: string; subId?: string; items: Profile[] }[] = [
    { title: "Мои серверы", items: state.profiles.filter((p) => !p.subscriptionId) },
    ...state.subscriptions.map((s) => ({
      title: s.name,
      subId: s.id,
      items: state.profiles.filter((p) => p.subscriptionId === s.id),
    })),
  ].filter((g) => g.items.length > 0);

  const statusText = busy ? (state.connected ? "Переключение…" : "Подключение…") : state.connected ? "Подключено" : "Не подключено";

  return (
    <>
      <section className="hero">
        <div className={`power-wrap ${state.connected ? "on" : ""} ${busy ? "busy" : ""}`}>
          <span className="ring r1" />
          <span className="ring r2" />
          <button
            className="power"
            onClick={toggle}
            disabled={busy}
            aria-label={state.connected ? "Отключить" : "Подключить"}
          >
            <PowerIcon size={52} />
          </button>
        </div>
        <div className="status">{statusText}</div>
        <div className="status-sub">
          {state.connected && connectedSince ? <Timer since={connectedSince} /> : "Нажмите, чтобы подключиться"}
        </div>
        {state.connected && traffic && (
          <div className="traffic" title={`Всего: ↓ ${formatBytes(traffic.download)} · ↑ ${formatBytes(traffic.upload)}`}>
            <span>↓ {formatBytes(traffic.downSpeed)}/с</span>
            <span>↑ {formatBytes(traffic.upSpeed)}/с</span>
          </div>
        )}
        {state.proxyOnly && state.connected && (
          <div className="chip">Системный прокси · 127.0.0.1:{state.proxyPort ?? "…"}</div>
        )}
      </section>

      <section className="current card">
        {selectedProfile ? (
          <>
            <Badge name={selectedProfile.name} />
            <div className="grow">
              <div className="caption">Сервер</div>
              <div className="title">{countryOf(selectedProfile.name).label}</div>
            </div>
          </>
        ) : (
          <>
            <span className="badge auto">
              <BoltIcon size={18} />
            </span>
            <div className="grow">
              <div className="caption">Сервер</div>
              <div className="title">{autoTitle(state, traffic?.current)}</div>
            </div>
          </>
        )}
        <div className="current-actions">
          <button
            className="icon-btn"
            onClick={measure}
            disabled={pinging}
            title="Проверить задержку серверов"
          >
            <span className={pinging ? "spin" : ""}>
              <GaugeIcon size={18} />
            </span>
          </button>
          {state.subscriptions.length > 0 && (
            <button
              className="icon-btn"
              title="Обновить подписки"
              disabled={busy}
              onClick={() =>
                run(async () => {
                  const errors = await api.refreshSubscriptions();
                  if (errors.length) throw errors.join("\n");
                }, "Подписки обновлены")
              }
            >
              <RefreshIcon size={18} />
            </button>
          )}
        </div>
      </section>
      {pingError && <div className="alert error">Не удалось измерить задержку: {pingError}</div>}

      <ul className="servers">
        <li className={isSelected({ kind: "auto" }) ? "selected" : ""} onClick={() => !busy && choose({ kind: "auto" })}>
          <span className="badge auto">
            <BoltIcon size={18} />
          </span>
          <div className="grow">
            <div className="name">Авто</div>
            <div className="meta">Лучший из {state.profiles.length} · проверка каждые 3 мин</div>
          </div>
          <span className="radio" />
        </li>
      </ul>

      {groups.map((g) => (
        <section key={g.subId ?? "manual"}>
          <div className="group-title">
            <span>{g.title}</span>
            {g.subId && (
              <ConfirmButton
                className="link danger"
                confirmLabel="Точно удалить подписку?"
                onConfirm={() => run(() => api.deleteSubscription(g.subId!))}
              >
                Удалить подписку
              </ConfirmButton>
            )}
          </div>
          <ul className="servers">
            {g.items.map((p) => {
              const sel: Selection = { kind: "profile", id: p.id };
              return (
                <li key={p.id} className={isSelected(sel) ? "selected" : ""} onClick={() => !busy && choose(sel)}>
                  <Badge name={p.name} />
                  <div className="grow">
                    <div className="name">{countryOf(p.name).label}</div>
                    <div className="meta">{describeServer(p.server)}</div>
                  </div>
                  <Ping value={pings[p.id]} pending={pinging && !(p.id in pings)} />
                  {!p.subscriptionId && (
                    <ConfirmButton
                      className="icon-btn ghost danger"
                      title="Удалить"
                      confirmLabel="Удалить?"
                      onConfirm={() => run(() => api.deleteProfile(p.id))}
                    >
                      <TrashIcon size={16} />
                    </ConfirmButton>
                  )}
                  <span className="radio" />
                </li>
              );
            })}
          </ul>
        </section>
      ))}

      <footer className="credits">
        Tunly {__APP_VERSION__} · Разработано Sponjik, Wdloona и Claude
      </footer>
    </>
  );
}

function Badge({ name }: { name: string }) {
  const { code } = countryOf(name);
  if (!code) {
    return (
      <span className="badge">
        <GlobeIcon size={18} />
      </span>
    );
  }
  return (
    <span className="badge" style={{ "--hue": badgeHue(code) } as CSSProperties}>
      {code}
    </span>
  );
}

function Timer({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);
  const s = Math.max(0, Math.floor((now - since) / 1000));
  const pad = (n: number) => String(n).padStart(2, "0");
  return (
    <span className="timer">
      {pad(Math.floor(s / 3600))}:{pad(Math.floor((s % 3600) / 60))}:{pad(s % 60)}
    </span>
  );
}

/** «Реальная задержка»: время HEAD-запроса через сервер, а не TCP-пинг до IP. */
function Ping({ value, pending }: { value: number | null | undefined; pending: boolean }) {
  if (pending) return <span className="ping muted">…</span>;
  if (value === undefined) return null;
  if (value === null) {
    return (
      <span className="ping bad" title="Запрос через сервер не прошёл за 5 секунд">
        нет связи
      </span>
    );
  }
  const level = value < 300 ? "good" : value < 800 ? "ok" : "bad";
  const bars = level === "good" ? 3 : level === "ok" ? 2 : 1;
  return (
    <span className={`ping ${level}`} title="Реальная задержка: запрос через этот сервер">
      <span className="bars">
        {[1, 2, 3].map((i) => (
          <i key={i} className={i <= bars ? "lit" : ""} />
        ))}
      </span>
      {value} мс
    </span>
  );
}

interface Traffic extends Stats {
  downSpeed: number;
  upSpeed: number;
}

/** Раз в секунду спрашивает у ядра счётчики трафика и считает скорость. */
function useTraffic(connected: boolean): Traffic | null {
  const [traffic, setTraffic] = useState<Traffic | null>(null);
  useEffect(() => {
    if (!connected) {
      setTraffic(null);
      return;
    }
    let prev: { at: number; s: Stats } | null = null;
    let stopped = false;
    const tick = async () => {
      const s = await api.stats().catch(() => null);
      if (stopped || !s) return;
      const at = Date.now();
      const dt = prev ? (at - prev.at) / 1000 : 0;
      setTraffic({
        ...s,
        downSpeed: prev && dt > 0 ? Math.max(0, (s.download - prev.s.download) / dt) : 0,
        upSpeed: prev && dt > 0 ? Math.max(0, (s.upload - prev.s.upload) / dt) : 0,
      });
      prev = { at, s };
    };
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [connected]);
  return traffic;
}

function autoTitle(state: AppState, current: string | null | undefined): string {
  const server = current && state.profiles.find((p) => p.id === current);
  return server ? `Авто → ${countryOf(server.name).label}` : "Авто — самый быстрый";
}

/**
 * Удаление в два клика. `window.confirm` во встроенном WebView (WebKit на
 * macOS) может не показываться и всегда возвращать «нет».
 */
function ConfirmButton(props: {
  className: string;
  title?: string;
  confirmLabel: string;
  onConfirm: () => void;
  children: ReactNode;
}) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const t = window.setTimeout(() => setArmed(false), 3000);
    return () => window.clearTimeout(t);
  }, [armed]);
  return (
    <button
      className={`${props.className} ${armed ? "armed" : ""}`}
      title={props.title}
      onClick={(e) => {
        e.stopPropagation();
        if (armed) {
          setArmed(false);
          props.onConfirm();
        } else {
          setArmed(true);
        }
      }}
    >
      {armed ? props.confirmLabel : props.children}
    </button>
  );
}
