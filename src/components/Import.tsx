import { useEffect, useRef, useState } from "react";
import { api, errorText, looksImportable, UNTRUSTED_CERT } from "../api";
import type { Run } from "../App";
import { decodeQr } from "../qr";
import { ClipboardIcon, QrIcon } from "../icons";

interface Props {
  busy: boolean;
  run: Run;
  /** Текст, с которым открыть вкладку (например, подписка, ждущая подтверждения). */
  initialText?: string;
  onDone: () => void;
}

export function Import({ busy, run, initialText = "", onDone }: Props) {
  const [text, setText] = useState(initialText);
  const [pasteError, setPasteError] = useState<string | null>(null);

  const paste = async () => {
    setPasteError(null);
    const clip = await api.readClipboard().catch(() => "");
    if (clip.trim()) setText(clip.trim());
    else setPasteError("В буфере обмена нет текста. Скопируйте ссылку и попробуйте снова.");
  };

  // Открыли с готовой ссылкой — сразу пробуем добавить (появится запрос про сертификат).
  useEffect(() => {
    if (initialText && looksImportable(initialText)) submit();
  }, []);
  const [qrError, setQrError] = useState<string | null>(null);
  // Подписка по https с непроверяемым сертификатом (частый случай у 3x-ui на IP-адресе).
  const [certHost, setCertHost] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);

  const fromImage = async (image: Blob) => {
    setQrError(null);
    const data = await decodeQr(image).catch(() => null);
    if (data) setText(data);
    else setQrError("QR-код не найден на изображении. Попробуйте обрезать картинку ближе к коду.");
  };

  // Ctrl+V со скриншотом QR-кода в любом месте вкладки.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const image = [...(e.clipboardData?.files ?? [])].find((f) => f.type.startsWith("image/"));
      if (image) {
        e.preventDefault();
        fromImage(image);
      }
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, []);

  const submit = (insecure = false) =>
    run(async () => {
      let report;
      try {
        report = await api.importText(text, insecure);
      } catch (e) {
        if (!errorText(e).startsWith(UNTRUSTED_CERT)) throw e;
        setCertHost(hostOf(text));
        return false;
      }
      setCertHost(null);
      if (report.added > 0) {
        setText("");
        onDone();
      }
      if (report.errors.length) {
        throw `Добавлено серверов: ${report.added}. Пропущено:\n• ${report.errors.slice(0, 5).join("\n• ")}`;
      }
      if (report.added === 0) throw "Эти серверы уже есть в списке.";
    }, "Серверы добавлены");

  return (
    <div
      className={`import ${dragging ? "dragging" : ""}`}
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        const file = e.dataTransfer.files[0];
        if (file?.type.startsWith("image/")) fromImage(file);
        else file?.text().then(setText);
      }}
    >
      <h2 className="page-title">Добавить сервер</h2>
      <div className="import-editor card">
        <div className="toolbar import-tools">
          <button onClick={paste}><ClipboardIcon size={18} />Вставить</button>
          <button onClick={() => fileInput.current?.click()}><QrIcon size={18} />QR из картинки</button>
        </div>
        <label className="label" htmlFor="import-text">
          Ссылка, подписка или конфиг WireGuard
        </label>
        <textarea
          id="import-text"
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={
            "vless:// trojan:// vmess:// ss://\nhysteria2:// tuic:// wireguard://\nhttps://panel.example.com/sub/…\n\nили содержимое .conf-файла"
          }
          rows={8}
          spellCheck={false}
          autoFocus
        />
        <div className="toolbar import-submit">
          <span className="muted small">По одной ссылке на строку</span>
          <button className="primary" onClick={() => submit()} disabled={busy || !text.trim()}>
            {busy ? "Добавляю…" : "Добавить"}
          </button>
        </div>
      </div>
      <p className="import-drop muted small">Перетащите изображение с QR-кодом или файл .conf в окно.</p>
      <input
        ref={fileInput}
        type="file"
        accept="image/*,.conf,.txt"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          e.target.value = "";
          if (!file) return;
          if (file.type.startsWith("image/")) fromImage(file);
          else file.text().then(setText);
        }}
      />
      {certHost && (
        <div className="alert warn">
          <b>Сертификат сервера подписки не подтверждён</b>
          <p>
            {certHost} использует самоподписанный сертификат или сертификат на другое имя — так часто бывает у панелей
            3x-ui, открытых по IP-адресу. Загружайте без проверки, только если это ваш сервер или сервер, которому вы
            доверяете: при перехвате соединения посторонний сможет подменить список серверов.
          </p>
          <div className="toolbar">
            <button onClick={() => setCertHost(null)}>Отмена</button>
            <button className="primary" onClick={() => submit(true)} disabled={busy}>
              Всё равно загрузить
            </button>
          </div>
        </div>
      )}
      {pasteError && <div className="alert error">{pasteError}</div>}
      {qrError && <div className="alert error">{qrError}</div>}
    </div>
  );
}

function hostOf(url: string): string {
  try {
    return new URL(url.trim()).host;
  } catch {
    return "Сервер";
  }
}
