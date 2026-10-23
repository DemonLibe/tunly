import { invoke } from "@tauri-apps/api/core";

export type Transport =
  | { type: "tcp" }
  | { type: "ws"; path: string; host?: string }
  | { type: "grpc"; serviceName: string }
  | { type: "httpupgrade"; path: string; host?: string };

export type Server =
  | {
      protocol: "vless";
      host: string;
      port: number;
      security: "none" | "tls" | "reality";
      transport: Transport;
    }
  | { protocol: "wireguard"; host: string; port: number };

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
  setRouting: (routing: RoutingSettings) => invoke<RoutingSettings>("set_routing", { routing }),
  setProxyOnly: (value: boolean) => invoke<void>("set_proxy_only", { value }),
  pingAll: () => invoke<Record<string, number | null>>("ping_all"),
  connect: () => invoke<void>("connect"),
  disconnect: () => invoke<void>("disconnect"),
  getLogs: () => invoke<string[]>("get_logs"),
};

/** Префикс ошибки «сертификат сервера подписки не прошёл проверку» (см. net.rs). */
export const UNTRUSTED_CERT = "untrusted-certificate:";

/** Ошибки команд Tauri приходят строкой. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

export function describeServer(s: Server): string {
  if (s.protocol === "wireguard") return "WireGuard";
  const security = s.security === "reality" ? "Reality" : s.security === "tls" ? "TLS" : "";
  const transport = s.transport.type === "tcp" ? "" : s.transport.type.toUpperCase();
  return ["VLESS", security, transport].filter(Boolean).join(" · ");
}
