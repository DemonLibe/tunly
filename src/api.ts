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

export interface Profile {
  id: string;
  name: string;
  subscriptionId?: string;
  server: Server;
}

export interface Subscription {
  id: string;
  name: string;
  url: string;
  updatedAt: number;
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
}

export interface ImportReport {
  added: number;
  errors: string[];
}

export const api = {
  getState: () => invoke<AppState>("get_state"),
  importText: (text: string, insecure = false) => invoke<ImportReport>("import_text", { text, insecure }),
  refreshSubscriptions: () => invoke<string[]>("refresh_subscriptions"),
  deleteProfile: (id: string) => invoke<void>("delete_profile", { id }),
  deleteSubscription: (id: string) => invoke<void>("delete_subscription", { id }),
  select: (selection: Selection) => invoke<void>("select", { selection }),
  setRouting: (routing: RoutingSettings) =>
    invoke<{ routing: RoutingSettings; rejected: string[] }>("set_routing", { routing }),
  setProxyOnly: (value: boolean) => invoke<void>("set_proxy_only", { value }),
  pingAll: () => invoke<Record<string, number | null>>("ping_all"),
  connect: () => invoke<void>("connect"),
  disconnect: () => invoke<void>("disconnect"),
  getLogs: () => invoke<string[]>("get_logs"),
  stats: () => invoke<Stats | null>("stats"),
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
