import { CSSProperties, ReactNode, useEffect, useRef, useState } from "react";
import QRCode from "qrcode";
import { hasFlag } from "country-flag-icons";
import {
  api,
  AppState,
  describeServer,
  errorText,
  formatBytes,
  IpInfo,
  Profile,
  Selection,
  Stats,
  Subscription,
  timeAgo,
} from "../api";
import type { Run } from "../App";
import { badgeHue, countryName, countryOf, explicitFlag } from "../country";
import {
  BoltIcon,
  ClipboardIcon,
  CloseIcon,
  CopyIcon,
  EditIcon,
  GaugeIcon,
  GlobeIcon,
  MoreIcon,
  PlusIcon,
  PowerIcon,
  QrIcon,
  RefreshIcon,
  SearchIcon,
  SortIcon,
  TrashIcon,
} from "../icons";

interface Props {
  state: AppState;
  busy: boolean;
  run: Run;
  notify: (text: string) => void;
  connectedSince: number | null;
  reconnectIfNeeded: () => Promise<void>;
  goImport: () => void;
  onPaste: () => void;
}

// Результаты замера живут дольше компонента: экран пересоздаётся при каждой
// смене вкладки, и без этого задержки пропадали бы и мерились заново.
let pingCache: { key: string; pings: Record<string, number | null> } = { key: "", pings: {} };

/** С какого числа серверов показывать поиск и сортировку. */
const TOOLS_FROM = 6;
const SORT_KEY = "tunly-sort-by-ping";
const COLLAPSED_KEY = "tunly-collapsed-subscriptions";

export function Home({ state, busy, run, notify, connectedSince, reconnectIfNeeded, goImport, onPaste }: Props) {
  const profilesKey = state.profiles.map((p) => p.id).join(",");
  const [pings, setPings] = useState(pingCache.pings);
  const [pinging, setPinging] = useState(false);
  const [checkingSubscription, setCheckingSubscription] = useState<string | null>(null);
  const [pingError, setPingError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [sortByPing, setSortByPing] = useState(() => localStorage.getItem(SORT_KEY) === "1");
  const [collapsedSubscriptions, setCollapsedSubscriptions] = useState<Set<string>>(() => {
    try {
      const ids: unknown = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]");
      if (Array.isArray(ids)) return new Set(ids.filter((id): id is string => typeof id === "string"));
    } catch {
      // Настройки оформления могут быть недоступны.
    }
    return new Set();
  });

  useEffect(() => {
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...collapsedSubscriptions]));
    } catch {
      // Сворачивание по-прежнему работает на открытой вкладке.
    }
  }, [collapsedSubscriptions]);

  function toggleSubscription(id: string) {
    setCollapsedSubscriptions((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  const [subscriptionDraft, setSubscriptionDraft] = useState<{ id: string; name: string } | null>(null);
  /** Сервер, у которого раскрыты действия. */
  const [openId, setOpenId] = useState<string | null>(null);
  const [qrFor, setQrFor] = useState<Profile | null>(null);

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

  const measureSubscription = async (id: string) => {
    setCheckingSubscription(id);
    setPingError(null);
    try {
      const result = await api.pingAll(id);
      const merged = { ...pingCache.pings, ...result };
      pingCache = { ...pingCache, pings: merged };
      setPings(merged);
    } catch (error) {
      setPingError(errorText(error));
    } finally {
      setCheckingSubscription(null);
    }
  };

  // Автозамер — только когда изменился список серверов. Работает и при
  // включённом VPN: замер идёт мимо туннеля, напрямую через каждый сервер.
  useEffect(() => {
    if (state.profiles.length > 0 && pingCache.key !== profilesKey) measure();
  }, [profilesKey]);

  const traffic = useTraffic(state.connected);
  const onlySelected = state.routing.mode === "only";
  const ip = useExternalIp(state.connected && !onlySelected, traffic?.current ?? null);

  const choose = (selection: Selection) =>
    run(async () => {
      await api.select(selection);
      await reconnectIfNeeded();
    });

  const toggle = () => run(() => (state.connected ? api.disconnect() : api.connect()));

  const isSelected = (s: Selection) =>
    s.kind === state.selected.kind &&
    (s.kind === "auto" || (state.selected.kind === "profile" && state.selected.id === s.id));

  const copyLink = (p: Profile) =>
    api
      .writeClipboard(p.link ?? "")
      .then(() => notify("Ссылка скопирована"))
      .catch((e) => setPingError(errorText(e)));

  if (state.profiles.length === 0) {
    return (
      <div className="dashboard">
        <section className="hero">
          <div className="connection-dial" aria-hidden="true"><PowerIcon size={34} /></div>
          <h1 className="status">Не подключено</h1>
          <p className="status-sub">Для подключения нужен сервер.</p>
        </section>
        <section className="empty">
          <div className="empty-art" aria-hidden="true"><GlobeIcon size={26} /></div>
          <h2>Добавьте первый сервер</h2>
          <p>Импортируйте ссылку на сервер или подписку, чтобы подключиться к VPN.</p>
          <div className="empty-actions">
            <button className="primary" onClick={onPaste} disabled={busy}>
              <ClipboardIcon size={18} />
              Вставить из буфера
            </button>
            <button className="link" onClick={goImport}>QR-код, файл или ввод вручную</button>
          </div>
        </section>
      </div>
    );
  }

  const selectedProfile =
    state.selected.kind === "profile"
      ? state.profiles.find((p) => state.selected.kind === "profile" && p.id === state.selected.id)
      : undefined;

  const needle = query.trim().toLowerCase();
  const visible = (items: Profile[]) => {
    const found = needle
      ? items.filter((p) => `${p.name} ${describeServer(p.server)}`.toLowerCase().includes(needle))
      : items;
    if (!sortByPing) return found;
    // Быстрые сверху, недоступные и неизмеренные — в конце.
    const rank = (p: Profile) => pings[p.id] ?? Number.MAX_SAFE_INTEGER;
    return [...found].sort((a, b) => rank(a) - rank(b));
  };

  const allGroups: { title: string; sub?: Subscription; items: Profile[]; members?: Profile[] }[] = [
    { title: "Мои серверы", items: visible(state.profiles.filter((p) => !p.subscriptionId)) },
    ...state.subscriptions.map((s) => {
      const members = state.profiles.filter((p) => p.subscriptionId === s.id);
      return { title: s.customName ?? s.name, sub: s, items: visible(members), members };
    }),
  ];
  // Пустая подписка остаётся видна — иначе её нельзя ни обновить, ни удалить.
  const groups = allGroups.filter((g) => g.items.length > 0 || (g.sub && !needle));
  const nothingFound = needle && groups.every((g) => g.items.length === 0);

  const statusText = busy
    ? state.connected
      ? "Переключение…"
      : "Подключение…"
    : state.connected
      ? "Подключено"
      : state.blocked
        ? "Интернет заблокирован"
        : "Не подключено";

  return (
    <div className="dashboard">
      <section className={`hero ${state.connected ? "on" : ""} ${state.blocked ? "blocked" : ""}`}>
        <div className="connection-dial" aria-hidden="true"><PowerIcon size={34} /></div>
        <h1 className="status">{statusText}</h1>
        {state.connected && connectedSince && <Timer since={connectedSince} />}
        {state.blocked && <p className="status-sub">Kill switch закрыл доступ в интернет.</p>}
        <button className="power" onClick={toggle} disabled={busy}>
          {state.connected ? "Отключить" : "Подключить"}
        </button>
        {state.blocked && (
          <button className="unblock" disabled={busy} onClick={() => run(() => api.disconnect())}>
            Разблокировать интернет
          </button>
        )}
        {state.connected && traffic && (
          <div className="traffic" title={`Всего: ↓ ${formatBytes(traffic.download)} · ↑ ${formatBytes(traffic.upload)}`}>
            <span>↓ {formatBytes(traffic.downSpeed)}/с</span>
            <span>↑ {formatBytes(traffic.upSpeed)}/с</span>
          </div>
        )}
        {state.connected && (
          <div className="chips-row">
            {onlySelected ? (
              <span className="chip" title="Режим на вкладке «Маршруты»: через VPN идут только выбранные сайты и приложения">
                Через VPN — только выбранное
              </span>
            ) : ip === "loading" ? (
              <span className="chip">Проверяю IP…</span>
            ) : ip === "unavailable" ? (
              <span className="chip">Не удалось проверить внешний IP</span>
            ) : ip ? (
              <span className="chip" title="Таким ваш адрес видят сайты">
                Ваш IP: {ip.ip}
                {ip.country ? ` · ${ip.country}` : ""}
              </span>
            ) : null}
            {state.proxyOnly && <span className="chip">Системный прокси · порт {state.proxyPort ?? "…"}</span>}
          </div>
        )}
      </section>

      <section className="server-library" aria-label="Серверы">
        <div className="server-library-heading">
          <h2>Серверы</h2>
          <button className="icon-btn" onClick={goImport} aria-label="Добавить сервер">
            <PlusIcon size={19} />
          </button>
        </div>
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
            <button className="icon-btn" onClick={measure} disabled={pinging || checkingSubscription !== null} title="Проверить задержку серверов">
              <span className={pinging ? "spin" : ""}>
                <GaugeIcon size={18} />
              </span>
            </button>
          </div>
        </section>
        {pingError && (
          <div className="alert error" onClick={() => setPingError(null)}>
            {pingError}
          </div>
        )}

        {state.profiles.length >= TOOLS_FROM && (
          <div className="list-tools">
            <label className="search">
              <SearchIcon size={16} />
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Поиск сервера"
                spellCheck={false}
              />
            </label>
            <button
              className={`icon-btn ${sortByPing ? "active" : ""}`}
              title={sortByPing ? "Сортировка: сначала быстрые" : "Сортировать по задержке"}
              aria-pressed={sortByPing}
              onClick={() => {
                localStorage.setItem(SORT_KEY, sortByPing ? "0" : "1");
                setSortByPing(!sortByPing);
              }}
            >
              <SortIcon size={18} />
            </button>
          </div>
        )}

        {!needle && (
          <ul className="servers">
            <li className={isSelected({ kind: "auto" }) ? "selected" : ""}>
              <div className="row" onClick={() => !busy && choose({ kind: "auto" })}>
                <span className="badge auto">
                  <BoltIcon size={18} />
                </span>
                <div className="grow">
                  <div className="name">Авто</div>
                  <div className="meta">Лучший из {state.profiles.length} · проверка каждые 3 мин</div>
                </div>
                <span className="radio" />
              </div>
            </li>
          </ul>
        )}

        {nothingFound && <p className="muted not-found">По запросу «{query.trim()}» ничего не найдено.</p>}

        {groups.map((g) => {
          const subscription = g.sub;
          const members = g.members ?? [];
          const bestPing = subscriptionPing(members, pings);
          const listId = subscription ? `subscription-servers-${subscription.id}` : undefined;
          const expanded = !subscription || Boolean(needle) || !collapsedSubscriptions.has(subscription.id);
          return (
            <section key={subscription?.id ?? "manual"} className={subscription ? "subscription-card card" : undefined}>
              <div className="group-title">
                {subscription ? (
                  <button
                    className="subscription-toggle"
                    aria-expanded={expanded}
                    aria-controls={listId}
                    disabled={Boolean(needle)}
                    onClick={() => toggleSubscription(subscription.id)}
                  >
                    <span className="subscription-chevron" aria-hidden="true" />
                    <SubscriptionTitle title={g.title} />
                    <span className="subscription-count" aria-label={`Серверов: ${g.items.length}`}>{g.items.length}</span>
                  </button>
                ) : <SubscriptionTitle title={g.title} />}
                {subscription && (
                  <>
                    <button
                      className="link"
                      disabled={busy}
                      title="Обновить подписку"
                      onClick={() =>
                        run(async () => {
                          const errors = await api.refreshSubscription(subscription.id);
                          if (errors.length) throw errors.join("\n");
                        }, "Подписка обновлена")
                      }
                    >
                      <RefreshIcon size={14} />
                      Обновить
                    </button>
                    <button className="icon-btn ghost" disabled={busy} type="button"
                      title="Переименовать подписку" aria-label="Переименовать подписку"
                      onClick={() => setSubscriptionDraft({ id: subscription.id, name: subscription.customName ?? "" })}>
                      <EditIcon size={16} />
                    </button>
                    <ConfirmButton
                      className="link danger"
                      confirmLabel="Точно удалить?"
                      onConfirm={() => run(() => api.deleteSubscription(subscription.id))}
                    >
                      Удалить
                    </ConfirmButton>
                  </>
                )}
              </div>
              {subscription && subscriptionDraft?.id === subscription.id && (
                <form className="subscription-rename" onSubmit={(event) => {
                  event.preventDefault();
                  void run(async () => {
                    await api.renameSubscription(subscription.id, subscriptionDraft.name);
                    setSubscriptionDraft(null);
                  });
                }}>
                  <label>
                    <span className="small">Название подписки</span>
                    <input autoFocus disabled={busy} value={subscriptionDraft.name} maxLength={80}
                      placeholder={subscription.name}
                      onChange={(event) => setSubscriptionDraft({ id: subscription.id, name: event.target.value })} />
                  </label>
                  <span className="muted small">Пустое поле возвращает название провайдера.</span>
                  <div className="subscription-rename-actions">
                    <button type="submit" className="primary" disabled={busy}>Сохранить</button>
                    <button type="button" disabled={busy} onClick={() => setSubscriptionDraft(null)}>Отмена</button>
                  </div>
                </form>
              )}
              {subscription && (
                <>
                  <SubscriptionInfo sub={subscription} />
                  <div className="subscription-ping">
                    <button className="link" type="button"
                      aria-label={`Проверить задержку: ${g.title}`}
                      disabled={pinging || checkingSubscription !== null || members.length === 0}
                      onClick={() => void measureSubscription(subscription.id)}>
                      <GaugeIcon size={15} />
                      Проверить задержку
                    </button>
                    <span className="muted small" role="status">
                      {checkingSubscription === subscription.id ? "Замер…" : bestPing === null
                        ? "Серверы недоступны"
                        : bestPing === undefined ? "Нет замера" : `Лучший пинг: ${bestPing} мс`}
                    </span>
                  </div>
                </>
              )}
              <div id={listId} hidden={!expanded}>
                <ul className="servers">
                  {g.items.map((p) => (
                    <ServerRow
                      key={p.id}
                      profile={p}
                      selected={isSelected({ kind: "profile", id: p.id })}
                      open={openId === p.id}
                      ping={<Ping value={pings[p.id]} pending={(pinging || (checkingSubscription !== null && checkingSubscription === p.subscriptionId)) && !(p.id in pings)} />}
                      onSelect={() => !busy && choose({ kind: "profile", id: p.id })}
                      onToggle={() => setOpenId(openId === p.id ? null : p.id)}
                      onRename={(name) => run(() => api.renameProfile(p.id, name))}
                      onCopy={() => copyLink(p)}
                      onQr={() => setQrFor(p)}
                      onDelete={() => run(() => api.deleteProfile(p.id))}
                    />
                  ))}
                </ul>
              </div>
            </section>
          );
        })}

      </section>

      {qrFor && <QrModal profile={qrFor} onCopy={() => copyLink(qrFor)} onClose={() => setQrFor(null)} />}
    </div>
  );
}

function ServerRow(props: {
  profile: Profile;
  selected: boolean;
  open: boolean;
  ping: ReactNode;
  onSelect: () => void;
  onToggle: () => void;
  onRename: (name: string) => void;
  onCopy: () => void;
  onQr: () => void;
  onDelete: () => void;
}) {
  const { profile: p } = props;
  const manual = !p.subscriptionId;
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(p.name);

  const saveName = () => {
    setEditing(false);
    if (name.trim() && name.trim() !== p.name) props.onRename(name);
    else setName(p.name);
  };

  return (
    <li className={`${props.selected ? "selected" : ""} ${props.open ? "open" : ""}`}>
      <div className="row" onClick={editing ? undefined : props.onSelect}>
        <Badge name={p.name} />
        <div className="grow">
          {editing ? (
            <input
              className="rename"
              value={name}
              autoFocus
              maxLength={80}
              onChange={(e) => setName(e.target.value)}
              onBlur={saveName}
              onKeyDown={(e) => {
                if (e.key === "Enter") saveName();
                if (e.key === "Escape") {
                  setName(p.name);
                  setEditing(false);
                }
              }}
              onClick={(e) => e.stopPropagation()}
            />
          ) : (
            <div className="name">{countryOf(p.name).label}</div>
          )}
          <div className="meta">{describeServer(p.server)}</div>
        </div>
        {props.ping}
        <button
          className="icon-btn ghost more"
          title="Действия"
          aria-expanded={props.open}
          onClick={(e) => {
            e.stopPropagation();
            props.onToggle();
          }}
        >
          <MoreIcon size={18} />
        </button>
        <span className="radio" />
      </div>
      {props.open && (
        <div className="row-actions">
          {manual && (
            <button onClick={() => setEditing(true)}>
              <EditIcon size={15} />
              Переименовать
            </button>
          )}
          {p.link && (
            <>
              <button onClick={props.onCopy}>
                <CopyIcon size={15} />
                Ссылка
              </button>
              <button onClick={props.onQr}>
                <QrIcon size={15} />
                QR-код
              </button>
            </>
          )}
          {manual && (
            <ConfirmButton className="danger" confirmLabel="Точно удалить?" onConfirm={props.onDelete}>
              <TrashIcon size={15} />
              Удалить
            </ConfirmButton>
          )}
          {!manual && !p.link && <span className="muted small">Сервер из подписки — управляется панелью.</span>}
        </div>
      )}
    </li>
  );
}

/** Остаток трафика, срок действия и время обновления подписки. */
function SubscriptionInfo({ sub }: { sub: Subscription }) {
  const u = sub.usage;
  const parts: string[] = [];
  let level = "";
  let percent: number | null = null;
  if (u) {
    if (u.total > 0) {
      percent = Math.min(100, (u.used / u.total) * 100);
      parts.push(`${formatBytes(u.used)} из ${formatBytes(u.total)}`);
      if (percent >= 90) level = "bad";
      else if (percent >= 75) level = "ok";
    } else if (u.used > 0) {
      parts.push(`${formatBytes(u.used)} · без лимита`);
    }
    if (u.expire > 0) {
      const days = Math.ceil((u.expire - Date.now() / 1000) / 86400);
      const date = new Date(u.expire * 1000).toLocaleDateString("ru-RU", { day: "numeric", month: "short" });
      if (days <= 0) {
        parts.push("срок истёк");
        level = "bad";
      } else {
        parts.push(`до ${date}`);
        if (days <= 3) level = "bad";
        else if (days <= 7 && !level) level = "ok";
      }
    }
  }
  parts.push(`обновлено ${timeAgo(sub.updatedAt)}`);
  return (
    <div className={`sub-info ${level}`}>
      {percent !== null && (
        <div className="meter" role="progressbar" aria-valuenow={Math.round(percent)} aria-valuemin={0} aria-valuemax={100}>
          <i style={{ width: `${percent}%` }} />
        </div>
      )}
      <span>{parts.join(" · ")}</span>
    </div>
  );
}

function QrModal({ profile, onCopy, onClose }: { profile: Profile; onCopy: () => void; onClose: () => void }) {
  const [src, setSrc] = useState<string | null>(null);
  const [error, setError] = useState(false);
  useEffect(() => {
    QRCode.toDataURL(profile.link ?? "", { margin: 2, width: 520, errorCorrectionLevel: "M" })
      .then(setSrc)
      .catch(() => setError(true));
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [profile.link]);
  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal card" role="dialog" aria-label="QR-код сервера" onClick={(e) => e.stopPropagation()}>
        <button className="icon-btn ghost modal-close" onClick={onClose} title="Закрыть">
          <CloseIcon size={18} />
        </button>
        <div className="modal-title">{countryOf(profile.name).label}</div>
        <p className="muted small">Отсканируйте в VPN-приложении на телефоне, чтобы добавить этот сервер.</p>
        {error ? (
          <div className="alert error">Ссылка слишком длинная для QR-кода — скопируйте её текстом.</div>
        ) : (
          src && <img className="qr" src={src} alt="QR-код со ссылкой на сервер" />
        )}
        <button onClick={onCopy}>
          <CopyIcon size={16} />
          Скопировать ссылку
        </button>
      </div>
    </div>
  );
}

function CountryFlag({ code }: { code: string }) {
  return <span className={`country-flag flag:${code}`} role="img" aria-label={countryName(code)} />;
}

function SubscriptionTitle({ title }: { title: string }) {
  const country = explicitFlag(title);
  if (!country || !hasFlag(country.code)) {
    return <span className="group-name grow"><span>{title}</span></span>;
  }
  return (
    <span className="group-name grow">
      <CountryFlag code={country.code} />
      <span>{country.label}</span>
    </span>
  );
}

function Badge({ name }: { name: string }) {
  const { code } = countryOf(name);
  if (code && hasFlag(code)) {
    return <span className="badge badge-flag"><CountryFlag code={code} /></span>;
  }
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
function subscriptionPing(profiles: Profile[], pings: Record<string, number | null>) {
  let best: number | undefined;
  for (const profile of profiles) {
    const delay = pings[profile.id];
    if (typeof delay === "number") best = best === undefined ? delay : Math.min(best, delay);
  }
  if (best !== undefined) return best;
  return profiles.length > 0 && profiles.every((profile) => pings[profile.id] === null) ? null : undefined;
}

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

/**
 * Внешний IP после подключения — видно, что VPN действительно работает.
 * Перепроверяется, когда «Авто» переключается на другой сервер.
 */
function useExternalIp(enabled: boolean, server: string | null) {
  const [ip, setIp] = useState<IpInfo | "loading" | "unavailable" | null>(null);
  const request = useRef(0);
  useEffect(() => {
    const id = ++request.current;
    if (!enabled) {
      setIp(null);
      return;
    }
    setIp("loading");
    // Небольшая пауза: сразу после запуска туннель ещё поднимается.
    const timer = window.setTimeout(async () => {
      const info = await api.externalIp().catch(() => null);
      if (request.current === id) setIp(info ?? "unavailable");
    }, 1500);
    return () => window.clearTimeout(timer);
  }, [enabled, server]);
  return ip;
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
