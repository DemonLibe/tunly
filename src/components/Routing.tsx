import { useState } from "react";
import { api, AppState, RoutingSettings, SplitMode } from "../api";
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

  const toggleGroup = (id: string) =>
    setGroups((g) => (g.includes(id) ? g.filter((x) => x !== id) : [...g, id]));

  const applyPreset = () => {
    setMode("only");
    setGroups(IPLIST_PRESET);
  };

  const save = () =>
    run(async () => {
      const routing: RoutingSettings = {
        mode,
        domains: lines(domains),
        ips: lines(ips),
        apps: lines(apps),
        directRu,
        iplistGroups: groups,
      };
      const saved = await api.setRouting(routing);
      // Показываем, как сервер нормализовал ввод (например, обрезал https://).
      setDomains(saved.domains.join("\n"));
      setIps(saved.ips.join("\n"));
      setApps(saved.apps.join("\n"));
      setGroups(saved.iplistGroups);
      await reconnectIfNeeded();
    }, state.connected ? "Сохранено и применено" : "Сохранено");

  const listed = mode === "bypass" ? "идёт напрямую, мимо VPN" : "идёт через VPN";

  return (
    <div className="routing">
      <h2 className="page-title">Маршруты</h2>
      <div className="segmented">
        <button className={mode === "bypass" ? "active" : ""} onClick={() => setMode("bypass")}>
          Всё через VPN, кроме…
        </button>
        <button className={mode === "only" ? "active" : ""} onClick={() => setMode("only")}>
          Только выбранное
        </button>
      </div>
      <p className="muted small">
        Сайты, IP-адреса и приложения из полей ниже {listed}. Локальная сеть всегда идёт напрямую.
      </p>

      {mode === "bypass" && (
        <label className="switch card">
          <input type="checkbox" role="switch" checked={directRu} onChange={(e) => setDirectRu(e.target.checked)} />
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

      <Field label="Сайты" hint="youtube.com — вместе со всеми поддоменами" value={domains} onChange={setDomains} />
      <Field label="IP-адреса и подсети" hint="1.2.3.4 или 10.0.0.0/8" value={ips} onChange={setIps} />
      <Field
        label="Приложения"
        hint="Имя процесса: telegram.exe, firefox, Discord"
        value={apps}
        onChange={setApps}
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

      <div className="toolbar">
        <button className="primary" onClick={save} disabled={busy}>
          Сохранить
        </button>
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
