// Группы списков iplist.opencck.org (config/<группа>/ в github.com/rekryt/iplist).

export interface IplistGroup {
  id: string;
  label: string;
  hint: string;
}

export const IPLIST_GROUPS: IplistGroup[] = [
  { id: "youtube", label: "YouTube", hint: "youtube.com, ReVanced" },
  { id: "discord", label: "Discord", hint: "discord.com, discord.gg" },
  { id: "messengers", label: "Мессенджеры", hint: "Telegram, WhatsApp, Signal, Viber" },
  { id: "socials", label: "Соцсети", hint: "Instagram, Facebook, X, TikTok, LinkedIn" },
  { id: "ai", label: "ИИ-сервисы", hint: "ChatGPT, Claude, Gemini, Grok, Perplexity" },
  { id: "video", label: "Видео и кино", hint: "Netflix, HDRezka, LostFilm" },
  { id: "music", label: "Музыка", hint: "Spotify, SoundCloud, Deezer, Tidal" },
  { id: "news", label: "Новости и СМИ", hint: "BBC, DW, Meduza и др." },
  { id: "tools", label: "Сервисы", hint: "Notion, Proton, Miro, AnyDesk, Medium" },
  { id: "jetbrains", label: "JetBrains", hint: "IDE, плагины, AI Assistant" },
  { id: "games", label: "Игры", hint: "chess.com, itch.io, Nexus Mods" },
  { id: "torrent", label: "Торренты", hint: "RuTracker, Rutor, NNM-Club" },
  { id: "education", label: "Обучение", hint: "Duolingo, IEEE, Flibusta" },
  { id: "hosting", label: "Хостинг", hint: "Hetzner, GoDaddy, Namecheap" },
  { id: "finance", label: "Финансы", hint: "Wise и др." },
  { id: "anime", label: "Аниме", hint: "Crunchyroll, MyAnimeList, Shikimori" },
  { id: "art", label: "Арт и книги", hint: "Pixiv, DeviantArt, AO3" },
  { id: "shop", label: "Магазины", hint: "Ubiquiti и др." },
  { id: "porn", label: "18+", hint: "сайты для взрослых" },
  { id: "casino", label: "Казино", hint: "онлайн-казино" },
];

/** Набор для быстрой настройки «VPN только для заблокированного». */
export const IPLIST_PRESET = ["youtube", "discord", "messengers", "socials", "ai", "news", "tools", "jetbrains"];
