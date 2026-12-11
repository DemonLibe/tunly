import { invoke } from "@tauri-apps/api/core";

export type Transport =
  | { type: "tcp" }
  | { type: "ws"; path: string; host?: string }
  | { type: "grpc"; serviceName: string }
  | { type: "httpupgrade"; path: string; host?: string };

type Security = "none" | "tls" | "reality";

export type Server =
  | { protocol: "vless"; host: string; port: number; security: Security; transport: Transport }
  | { protocol: "trojan" | "vmess"; host: string; port: number; tls: { security: Security }; transport: Transport }
  | { protocol: "wireguard" | "shadowsocks" | "hysteria2" | "tuic"; host: string; port: number };

export interface Stats {
  upload: number;
  download: number;
  /** id профиля, через который сейчас идёт трафик. */
  current: string | null;
}

export interface ActiveConnection {
  id: string;
  metadata: {
    destinationIP: string;
    destinationPort: string;
    host: string;
    network: string;
    processPath: string;
  };
  upload: number;
  download: number;
  chains: string[];
  rule: string;
}

export interface ConnectionsSnapshot {
  uploadTotal: number;
  downloadTotal: number;
  connections: ActiveConnection[];
}

export interface Profile {
  id: string;
  name: string;
  subscriptionId?: string;
  /** Ссылка, из которой сервер импортирован (для «Поделиться»). */
  link?: string;
  server: Server;
}

export interface SubscriptionUsage {
  /** Израсходовано байт. */
  used: number;
  /** Лимит в байтах; 0 — безлимит. */
  total: number;
  /** Окончание подписки, секунды Unix; 0 — бессрочно. */
  expire: number;
}

export type Theme = "system" | "light" | "dark";

export interface AppSettings {
  autoconnect: boolean;
  theme: Theme;
  /** Блокировать интернет, если VPN неожиданно отключился (режим TUN). */
  killSwitch: boolean;
}

export interface IpInfo {
  ip: string;
  country: string | null;
}

export interface Subscription {
  id: string;
  name: string;
  customName?: string;
  url: string;
  /** Секунды Unix. */
  updatedAt: number;
  usage?: SubscriptionUsage;
}

export type SplitMode = "bypass" | "only";

export interface RoutingSettings {
  mode: SplitMode;
  domains: string[];
  ips: string[];
  apps: string[];
  directRu: boolean;
  iplistGroups: string[];
}

export type Selection = { kind: "auto" } | { kind: "profile"; id: string };

export interface AppState {
  /** Порт локального прокси текущего подключения (режим без TUN). */
  proxyPort: number | null;
  profiles: Profile[];
  subscriptions: Subscription[];
  routing: RoutingSettings;
  selected: Selection;
  proxyOnly: boolean;
  connected: boolean;
  settings: AppSettings;
  /** Запускается ли Tunly при входе в систему. */
  autostart: boolean;
  /** Kill switch сработал: VPN отключился, интернет заблокирован. */
  blocked: boolean;
}

export interface ImportReport {
  added: number;
  errors: string[];
}

export const api = {
  getState: () => invoke<AppState>("get_state"),
  importText: (text: string, insecure = false) => invoke<ImportReport>("import_text", { text, insecure }),
  refreshSubscription: (id: string) => invoke<string[]>("refresh_subscriptions", { id }),
  renameSubscription: (id: string, name: string) => invoke<void>("rename_subscription", { id, name }),
  deleteProfile: (id: string) => invoke<void>("delete_profile", { id }),
  deleteSubscription: (id: string) => invoke<void>("delete_subscription", { id }),
  select: (selection: Selection) => invoke<void>("select", { selection }),
  setRouting: (routing: RoutingSettings) =>
    invoke<{ routing: RoutingSettings; rejected: string[] }>("set_routing", { routing }),
  setProxyOnly: (value: boolean) => invoke<void>("set_proxy_only", { value }),
  pingAll: (subscriptionId?: string) => invoke<Record<string, number | null>>("ping_all", { subscriptionId }),
  connect: () => invoke<void>("connect"),
  disconnect: () => invoke<void>("disconnect"),
  getLogs: () => invoke<string[]>("get_logs"),
  stats: () => invoke<Stats | null>("stats"),
  getConnections: () => invoke<ConnectionsSnapshot | null>("get_connections"),
  closeConnection: (id: string) => invoke<void>("close_connection", { id }),
  setSettings: (settings: AppSettings) => invoke<void>("set_settings", { settings }),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
  renameProfile: (id: string, name: string) => invoke<void>("rename_profile", { id, name }),
  readClipboard: () => invoke<string>("read_clipboard"),
  writeClipboard: (text: string) => invoke<void>("write_clipboard", { text }),
  takeStartupNotice: () => invoke<string | null>("take_startup_notice"),
  externalIp: () => invoke<IpInfo | null>("external_ip"),
};

/** Префикс ошибки «сертификат сервера подписки не прошёл проверку» (см. net.rs). */
export const UNTRUSTED_CERT = "untrusted-certificate:";

/** Ошибки команд Tauri приходят строкой. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

const PROTOCOL_NAMES: Record<Server["protocol"], string> = {
  vless: "VLESS",
  trojan: "Trojan",
  vmess: "VMess",
  wireguard: "WireGuard",
  shadowsocks: "Shadowsocks",
  hysteria2: "Hysteria2",
  tuic: "TUIC",
};

export function describeServer(s: Server): string {
  const name = PROTOCOL_NAMES[s.protocol];
  if (!("transport" in s)) return name;
  const sec = s.protocol === "vless" ? s.security : s.tls.security;
  const security = sec === "reality" ? "Reality" : sec === "tls" ? "TLS" : "";
  const transport = s.transport.type === "tcp" ? "" : s.transport.type.toUpperCase();
  return [name, security, transport].filter(Boolean).join(" · ");
}

/** 1536 → «1,5 КБ». */
export function formatBytes(n: number): string {
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n.toLocaleString("ru-RU", { maximumFractionDigits: n < 10 && i > 0 ? 1 : 0 })} ${units[i]}`;
}

/** Похоже ли содержимое буфера на то, что можно импортировать. */
export function looksImportable(text: string): boolean {
  const t = text.trim();
  if (!t || t.length > 200_000) return false;
  if (t.includes("[Interface]")) return true;
  if (/^(vless|vmess|trojan|ss|hysteria2|hy2|tuic|wireguard|wg):\/\//im.test(t)) return true;
  // Одиночная ссылка http(s) — подписка.
  return /^https?:\/\/\S+$/i.test(t);
}

/** «5 минут назад», «2 дня назад». */
export function timeAgo(unixSeconds: number): string {
  const diff = Math.max(0, Date.now() / 1000 - unixSeconds);
  const rtf = new Intl.RelativeTimeFormat("ru", { numeric: "auto" });
  if (diff < 90) return "только что";
  if (diff < 3600) return rtf.format(-Math.round(diff / 60), "minute");
  if (diff < 86400) return rtf.format(-Math.round(diff / 3600), "hour");
  return rtf.format(-Math.round(diff / 86400), "day");
}
