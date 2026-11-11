import type { Theme } from "./api";

const KEY = "tunly-theme";
const media = window.matchMedia("(prefers-color-scheme: dark)");
let current: Theme = "system";

function paint() {
  const dark = current === "dark" || (current === "system" && media.matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

/** Применяет тему и запоминает её, чтобы при следующем запуске не мигало. */
export function applyTheme(theme: Theme) {
  current = theme;
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // Хранилище недоступно — тема просто применится после загрузки настроек.
  }
  paint();
}

/** Вызывается до первой отрисовки: тема из прошлого запуска. */
export function initTheme() {
  try {
    const saved = localStorage.getItem(KEY);
    if (saved === "light" || saved === "dark" || saved === "system") current = saved;
  } catch {
    // см. выше
  }
  media.addEventListener("change", paint);
  paint();
}
