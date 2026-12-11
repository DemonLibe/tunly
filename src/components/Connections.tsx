import { useEffect, useState } from "react";
import { ActiveConnection, api, ConnectionsSnapshot, errorText, formatBytes } from "../api";
import { CloseIcon, SearchIcon } from "../icons";

function destination({ metadata }: ActiveConnection) {
  const host = metadata.host || metadata.destinationIP;
  if (!host) return "Неизвестный адрес";
  const address = host.includes(":") ? `[${host}]` : host;
  return metadata.destinationPort && metadata.destinationPort !== "0"
    ? `${address}:${metadata.destinationPort}`
    : address;
}

export function Connections({ connected }: { connected: boolean }) {
  const [snapshot, setSnapshot] = useState<ConnectionsSnapshot | null>(null);
  const [query, setQuery] = useState("");
  const [pollError, setPollError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [closing, setClosing] = useState<string | null>(null);

  useEffect(() => {
    setSnapshot(null);
    setPollError(null);
    setActionError(null);
    if (!connected) return;

    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const data = await api.getConnections();
        if (active) {
          setSnapshot(data);
          setPollError(null);
        }
      } catch (error) {
        if (active) setPollError(errorText(error));
      } finally {
        if (active) timer = window.setTimeout(poll, 1500);
      }
    };
    void poll();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [connected]);

  const needle = query.trim().toLowerCase();
  const connections = snapshot?.connections ?? [];
  const visible = connections.filter((connection) =>
    [destination(connection), connection.metadata.processPath, connection.metadata.network, connection.rule, ...connection.chains]
      .some((value) => value.toLowerCase().includes(needle)),
  );

  async function close(id: string) {
    setClosing(id);
    setActionError(null);
    try {
      await api.closeConnection(id);
      // The next poll reconciles the table with the controller.
    } catch (error) {
      setActionError(errorText(error));
    } finally {
      setClosing(null);
    }
  }

  return (
    <section>
      <h1 className="page-title">Соединения</h1>
      {!connected && <p className="muted">Подключите VPN, чтобы увидеть активные соединения.</p>}
      {connected && (
        <>
          {pollError && <p className="alert error" role="status">{pollError}</p>}
          {actionError && <p className="alert error" role="alert">{actionError}</p>}
          {!snapshot && !pollError && <p className="muted" role="status">Загрузка соединений…</p>}
          {snapshot && (
            <>
              <div className="connections-summary">
                <strong>Активных: {connections.length}</strong>
                <span>↓ {formatBytes(snapshot.downloadTotal)}</span>
                <span>↑ {formatBytes(snapshot.uploadTotal)}</span>
              </div>
              <label className="search connections-search">
                <SearchIcon size={16} />
                <input type="search" aria-label="Поиск соединений" placeholder="Адрес, приложение или правило"
                  value={query} onChange={(event) => setQuery(event.target.value)} />
              </label>
              <ul className="connections-list">
                {visible.map((connection) => (
                  <li className="card connection-row" key={connection.id}>
                    <div className="connection-destination">
                      <strong>{destination(connection)}</strong>
                      <span className="muted small">
                        {[connection.metadata.network.toUpperCase(), connection.metadata.processPath].filter(Boolean).join(" · ")}
                      </span>
                    </div>
                    <div className="connection-route muted small">
                      <span>{connection.chains.join(" → ")}</span>
                      <span>{connection.rule}</span>
                    </div>
                    <span className="connection-bytes">↓ {formatBytes(connection.download)} · ↑ {formatBytes(connection.upload)}</span>
                    <button className="icon-btn ghost" type="button" disabled={closing !== null}
                      aria-label={`Закрыть соединение ${destination(connection)}`}
                      onClick={() => void close(connection.id)}>
                      <CloseIcon size={18} />
                    </button>
                  </li>
                ))}
              </ul>
              {visible.length === 0 && (
                <p className="muted">{needle ? "Соединения по запросу не найдены." : "Активных соединений нет."}</p>
              )}
            </>
          )}
        </>
      )}
    </section>
  );
}
