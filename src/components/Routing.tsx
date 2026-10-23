import { useState } from "react";
import { api, AppState, RoutingSettings, SplitMode } from "../api";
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

  const save = () =>
    run(async () => {
      const routing: RoutingSettings = { mode, domains: lines(domains), ips: lines(ips), apps: lines(apps), directRu };
      const saved = await api.setRouting(routing);
      // Показываем, как сервер нормализовал ввод (например, обрезал https://).
      setDomains(saved.domains.join("\n"));
      setIps(saved.ips.join("\n"));
      setApps(saved.apps.join("\n"));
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
      <p className="muted small">Всё, что указано ниже, {listed}. Локальная сеть всегда идёт напрямую.</p>

      {mode === "bypass" && (
        <label className="switch card">
          <input type="checkbox" role="switch" checked={directRu} onChange={(e) => setDirectRu(e.target.checked)} />
          <span>
            Российские сайты напрямую
            <span className="muted small"> — .ru, .рф, а также списки geosite/geoip (Госуслуги, банки и т. п.)</span>
          </span>
        </label>
      )}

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
