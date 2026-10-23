import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Run } from "../App";
import { decodeQr } from "../qr";
import { QrIcon } from "../icons";

interface Props {
  busy: boolean;
  run: Run;
  onDone: () => void;
}

export function Import({ busy, run, onDone }: Props) {
  const [text, setText] = useState("");
  const [qrError, setQrError] = useState<string | null>(null);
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

  const submit = () =>
    run(async () => {
      const report = await api.importText(text);
      setText("");
      onDone();
      if (report.errors.length) {
        throw `Добавлено серверов: ${report.added}. Пропущено:\n• ${report.errors.slice(0, 5).join("\n• ")}`;
      }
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
      <label className="label" htmlFor="import-text">
        Ссылка, подписка или конфиг WireGuard
      </label>
      <textarea
        id="import-text"
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder={"vless://…\nwireguard://…\nhttps://panel.example.com/sub/…\n\nили содержимое .conf-файла"}
        rows={8}
        spellCheck={false}
        autoFocus
      />
      <div className="hints">
        <div>
          <b>Несколько ссылок</b> — по одной на строку
        </div>
        <div>
          <b>Ctrl+V</b> со скриншотом QR-кода
        </div>
        <div>
          <b>Перетащите</b> картинку или .conf-файл в окно
        </div>
      </div>

      <div className="toolbar">
        <button onClick={() => fileInput.current?.click()}>
          <QrIcon size={18} />
          QR из картинки
        </button>
        <button className="primary" onClick={submit} disabled={busy || !text.trim()}>
          {busy ? "Добавляю…" : "Добавить"}
        </button>
      </div>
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
      {qrError && <div className="notice error">{qrError}</div>}
    </div>
  );
}
