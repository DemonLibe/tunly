// Определение страны сервера по названию профиля. Флаги-эмодзи Windows не
// рисует (показывает буквы), поэтому в интерфейсе вместо них — бейдж с кодом.

const KEYWORDS: [string, string[]][] = [
  ["DE", ["герман", "germany", "deutschland", "франкфурт", "frankfurt", "berlin", "берлин"]],
  ["NL", ["нидерланд", "netherlands", "holland", "голланд", "amsterdam", "амстердам"]],
  ["FI", ["финлянд", "finland", "helsinki", "хельсинки"]],
  ["SE", ["швеци", "sweden", "stockholm", "стокгольм"]],
  ["EE", ["эстони", "estonia", "tallinn", "таллин"]],
  ["LV", ["латви", "latvia", "riga", "рига"]],
  ["LT", ["литв", "lithuania", "vilnius", "вильнюс"]],
  ["PL", ["польш", "poland", "warsaw", "варшав"]],
  ["FR", ["франци", "france", "paris", "париж"]],
  ["GB", ["британи", "united kingdom", "england", "london", "лондон", "англи"]],
  ["CH", ["швейцар", "switzerland", "zurich", "цюрих"]],
  ["AT", ["австри", "austria", "vienna", "вена"]],
  ["TR", ["турци", "turkey", "türkiye", "istanbul", "стамбул"]],
  ["KZ", ["казахстан", "kazakhstan", "almaty", "алматы"]],
  ["RU", ["росси", "russia", "москв", "moscow"]],
  ["US", ["сша", "usa", "united states", "america", "америк", "new york", "нью-йорк"]],
  ["CA", ["канад", "canada", "toronto", "торонто"]],
  ["JP", ["япони", "japan", "tokyo", "токио"]],
  ["SG", ["сингапур", "singapore"]],
  ["HK", ["гонконг", "hong kong"]],
  ["AE", ["оаэ", "emirates", "dubai", "дубай"]],
];

const REGIONAL_A = 0x1f1e6;

export interface Country {
  code: string;
  /** Название без эмодзи-флага в начале. */
  label: string;
}

export function countryOf(name: string): Country {
  const chars = [...name];
  const flag = chars
    .map((c) => c.codePointAt(0)! - REGIONAL_A)
    .findIndex((n, i, all) => n >= 0 && n < 26 && all[i + 1] >= 0 && all[i + 1] < 26);
  const label = name.replace(/[\u{1F1E6}-\u{1F1FF}]{2}\s*/gu, "").trim() || name;

  if (flag >= 0) {
    const code = String.fromCharCode(
      chars[flag].codePointAt(0)! - REGIONAL_A + 65,
      chars[flag + 1].codePointAt(0)! - REGIONAL_A + 65,
    );
    return { code, label };
  }
  const lower = name.toLowerCase();
  const found = KEYWORDS.find(([, words]) => words.some((w) => lower.includes(w)));
  // «uk» и «us» слишком короткие для поиска подстрокой — проверяем как слова.
  const word = lower.match(/\b(uk|us|de|nl|fi)\b/)?.[1]?.toUpperCase();
  return { code: found?.[0] ?? (word === "UK" ? "GB" : word) ?? "", label };
}

/** Стабильный цвет бейджа по коду страны. */
export function badgeHue(code: string): number {
  let h = 0;
  for (const c of code) h = (h * 31 + c.charCodeAt(0)) % 360;
  return h;
}
