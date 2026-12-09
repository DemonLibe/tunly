import { api, AppSettings, AppState, Theme } from "../api";
import type { Run } from "../App";
import { Logs } from "./Logs";

interface Props {
  state: AppState;
  run: Run;
  reconnectIfNeeded: () => Promise<void>;
}

const THEMES: { id: Theme; label: string }[] = [
  { id: "system", label: "Как в системе" },
  { id: "light", label: "Светлая" },
  { id: "dark", label: "Тёмная" },
];

export function Settings({ state, run, reconnectIfNeeded }: Props) {
  // Каждая настройка применяется и сохраняется сразу.
  const update = (patch: Partial<AppSettings>) => run(() => api.setSettings({ ...state.settings, ...patch }));

  return (
    <div className="settings">
      <h2 className="page-title">Настройки</h2>

      <div className="settings-grid">
        <section className="settings-group card">
          <h3 className="section-title">Запуск</h3>
          <Switch
            checked={state.autostart}
            onChange={(v) => run(() => api.setAutostart(v))}
            title="Запускать вместе с системой"
            hint="Tunly стартует при входе в систему и сворачивается в трей."
          />
          <Switch
            checked={state.settings.autoconnect}
            onChange={(v) => update({ autoconnect: v })}
            title="Подключаться при запуске"
            hint="VPN включается сам, как только открыта программа."
          />
        </section>
        <section className="settings-group card">
          <h3 className="section-title">Оформление</h3>
          <div className="segmented three">
            {THEMES.map((t) => (
              <button
                key={t.id}
                className={state.settings.theme === t.id ? "active" : ""}
                onClick={() => update({ theme: t.id })}
              >
                {t.label}
              </button>
            ))}
          </div>
        </section>
        <section className="settings-group card">
          <h3 className="section-title">Безопасность</h3>
          <Switch
            checked={state.settings.killSwitch && !state.proxyOnly}
            disabled={state.proxyOnly}
            onChange={(v) => update({ killSwitch: v })}
            title="Kill switch"
            hint={
              state.proxyOnly
                ? "Недоступно в режиме системного прокси: блокировать нечем. Отключите этот режим ниже."
                : "Если VPN неожиданно оборвётся, интернет блокируется, пока соединение не восстановится. Сайты и приложения, которые вы исключили из VPN, продолжают работать. Нажатие «Отключить» снимает блокировку."
            }
          />
        </section>
        <section className="settings-group card">
          <h3 className="section-title">Режим работы</h3>
          <Switch
            checked={state.proxyOnly}
            onChange={(v) =>
              run(async () => {
                await api.setProxyOnly(v);
                await reconnectIfNeeded();
              })
            }
            title="Системный прокси вместо TUN"
            hint="Не требует прав администратора. Браузеры и большинство программ пойдут через VPN, но игры и приложения, которые игнорируют системный прокси, — нет."
          />
        </section>
        <section className="settings-group card">
          <h3 className="section-title">Диагностика</h3>
          <details className="card details">
            <summary>Журнал подключения</summary>
            <Logs run={run} />
          </details>
        </section>
        <section className="settings-group card">
          <h3 className="section-title">О программе</h3>
          <div className="card about">
            <img src="/logo.svg" alt="" width={40} height={40} />
            <div>
              <div className="title">Tunly {__APP_VERSION__}</div>
              <div className="muted small">Разработано Sponjik, Wdloona и Claude</div>
              <div className="muted small">Ядро: sing-box</div>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}

function Switch(props: {
  checked: boolean;
  onChange: (v: boolean) => void;
  title: string;
  hint: string;
  disabled?: boolean;
}) {
  return (
    <label className={`switch card ${props.disabled ? "disabled" : ""}`}>
      <input
        type="checkbox"
        role="switch"
        checked={props.checked}
        disabled={props.disabled}
        onChange={(e) => props.onChange(e.target.checked)}
      />
      <span>
        {props.title}
        <span className="muted small hint">{props.hint}</span>
      </span>
    </label>
  );
}
