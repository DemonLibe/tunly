import { useEffect, useRef, useState } from "react";
import { api, AppState, errorText, SplitMode } from "../api";
import { IPLIST_GROUPS, IPLIST_PRESET } from "../iplist";
import type { Run } from "../App";

interface Props {
  state: AppState;
  busy: boolean;
  run: Run;
  reconnectIfNeeded: () => Promise<void>;
}

const lines = (s: string) => s.split(/[\n,]/).map((x) => x.trim()).filter(Boolean);

export function Routing({ state, busy, run, reconnectIfNeeded }: Props) {
  const r = state.routing;
  const [mode, setMode] = useState<SplitMode>(r.mode);
  const [domains, setDomains] = useState(r.domains.join("\n"));
  const [ips, setIps] = useState(r.ips.join("\n"));
  const [apps, setApps] = useState(r.apps.join("\n"));
  const [directRu, setDirectRu] = useState(r.directRu);
  const [groups, setGroups] = useState<string[]>(r.iplistGroups ?? []);

  const toggleGroup = (id: string) => {
    touched.current = true;
    setGroups((g) => (g.includes(id) ? g.filter((x) => x !== id) : [...g, id]));
  };

  const applyPreset = () => {
    touched.current = true;
    setMode("only");
    setGroups(IPLIST_PRESET);
  };

  // Настройки сохраняются сами: раньше изменения терялись при переходе на
  // другую вкладку, если не нажать «Сохранить» внизу страницы.
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved" | { error: string }>("idle");
  // Строки, которые не удалось разобрать: остальное сохранено, их — нет.
  const [rejected, setRejected] = useState<string[]>([]);
  const [unapplied, setUnapplied] = useState(false);
  const draft = useRef({ mode, domains, ips, apps, directRu, groups });
  draft.current = { mode, domains, ips, apps, directRu, groups };
  const timer = useRef<number | null>(null);
  const saving = useRef<Promise<void>>(Promise.resolve());
  const touched = useRef(false);
  const changedSinceApply = useRef(false);

  /** Сохраняет черновик; результат — текст ошибки или null. */
  const persist = (): Promise<string | null> => {
    timer.current = null;
    const d = draft.current;
    setSaveState("saving");
    const result = api
      .setRouting({
        mode: d.mode,
        domains: lines(d.domains),
        ips: lines(d.ips),
        apps: lines(d.apps),
        directRu: d.directRu,
        iplistGroups: d.groups,
      })
      .then((saved) => {
        setRejected(saved.rejected);
        setSaveState("saved");
        changedSinceApply.current = true;
        setUnapplied(true);
        return null;
      })
      .catch((e) => {
        const error = errorText(e);
        setSaveState({ error });
        return error;
      });
    saving.current = result.then(() => {});
    return result;
  };

  // Переключатели сохраняются сразу, текст — после паузы в наборе.
  useEffect(() => {
    if (!touched.current) return;
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(persist, 500);
  }, [mode, domains, ips, apps, directRu, groups]);

  const edit =
    <T,>(set: (v: T) => void) =>
    (v: T) => {
      touched.current = true;
      set(v);
    };

  const apply = () =>
    run(async () => {
      await saving.current;
      changedSinceApply.current = false;
      setUnapplied(false);
      await reconnectIfNeeded();
    }, "Правила применены");

  // Уход со вкладки: досохраняем недописанное и применяем к подключению.
  useEffect(
    () => () => {
      const flush = timer.current
        ? (window.clearTimeout(timer.current), persist())
        : saving.current.then(() => null);
      flush.then((error) => {
        // Вкладка уже закрыта — ошибку показываем общим уведомлением.
        if (error) run(() => Promise.reject(`Настройки маршрутов не сохранены: ${error}`));
        else if (changedSinceApply.current) run(reconnectIfNeeded);
      });
    },
    [],
  );

  const listed = mode === "bypass" ? "идёт напрямую, мимо VPN" : "идёт через VPN";

  return (
    <div className="routing">
      <h2 className="page-title">Маршруты</h2>
      <p className="muted small page-hint">
        Изменения сохраняются автоматически{state.connected ? " и применяются при выходе с этой вкладки" : ""}.
      </p>
      <div className="segmented">
        <button className={mode === "bypass" ? "active" : ""} onClick={() => edit(setMode)("bypass")}>
          Всё через VPN, кроме…
        </button>
        <button className={mode === "only" ? "active" : ""} onClick={() => edit(setMode)("only")}>
          Только выбранное
        </button>
      </div>
      <p className="muted small">
        Сайты, IP-адреса и приложения из полей ниже {listed}. Локальная сеть всегда идёт напрямую.
      </p>

      {mode === "bypass" && (
        <label className="switch card">
          <input type="checkbox" role="switch" checked={directRu} onChange={(e) => edit(setDirectRu)(e.target.checked)} />
          <span>
            Российские сайты напрямую
            <span className="muted small"> — .ru, .рф, а также списки geosite/geoip (Госуслуги, банки и т. п.)</span>
          </span>
        </label>
      )}

      <section className="iplist card">
        <div className="iplist-head">
          <div>
            <div className="label">Заблокированные ресурсы</div>
            <div className="muted small">
              Списки iplist.opencck.org — всегда через VPN, в любом режиме. Обновляются раз в сутки.
            </div>
          </div>
        </div>
        <div className="chips">
          {IPLIST_GROUPS.map((g) => (
            <button
              key={g.id}
              className={`chip-toggle ${groups.includes(g.id) ? "on" : ""}`}
              onClick={() => toggleGroup(g.id)}
              title={g.hint}
              aria-pressed={groups.includes(g.id)}
            >
              {g.label}
            </button>
          ))}
        </div>
        <button className="link" onClick={applyPreset}>
          Настроить «VPN только для заблокированного» — остальное напрямую
        </button>
      </section>

      <Field label="Сайты" hint="youtube.com — вместе со всеми поддоменами" value={domains} onChange={edit(setDomains)} />
      <Field label="IP-адреса и подсети" hint="1.2.3.4 или 10.0.0.0/8" value={ips} onChange={edit(setIps)} />
      <Field
        label="Приложения"
        hint="Имя процесса: telegram.exe, firefox, Discord"
        value={apps}
        onChange={edit(setApps)}
      />

      <label className="switch card">
        <input
          type="checkbox"
          checked={state.proxyOnly}
          onChange={(e) => run(async () => {
            await api.setProxyOnly(e.target.checked);
            await reconnectIfNeeded();
          })}
        />
        <span>
          Системный прокси вместо TUN
          <span className="muted small">
            {" "}— не требует прав администратора. Браузеры и большинство программ пойдут через VPN, но игры и
            некоторые приложения, игнорирующие системный прокси, — нет.
          </span>
        </span>
      </label>

      {rejected.length > 0 && (
        <div className="alert warn">
          <b>Эти строки не сохранены — исправьте их:</b>
          <p>{rejected.join("\n")}</p>
        </div>
      )}
      <div className={`save-state ${typeof saveState === "object" ? "error" : ""}`} role="status">
        {saveState === "saving" && "Сохраняю…"}
        {saveState === "saved" && (rejected.length ? "✓ Сохранено, кроме строк выше" : "✓ Сохранено")}
        {typeof saveState === "object" && `Не сохранено: ${saveState.error}`}
        {state.connected && unapplied && typeof saveState !== "object" && (
          <button className="link" onClick={apply} disabled={busy}>
            Применить сейчас
          </button>
        )}
      </div>
    </div>
  );
}

function Field(props: { label: string; hint: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="field">
      <span className="label">{props.label}</span>
      <textarea
        rows={4}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        placeholder={props.hint}
        spellCheck={false}
      />
    </label>
  );
}
