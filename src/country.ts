// Страна из флага в названии профиля или из известных названий и кодов.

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
const flagPair = /[\u{1F1E6}-\u{1F1FF}]{2}/u;
const flagPairsWithSpace = /[\u{1F1E6}-\u{1F1FF}]{2}\s*/gu;

export interface Country {
  code: string;
  /** Название для отображения рядом с флагом. */
  label: string;
}

export function countryName(code: string): string {
  return regionNames?.of(code) ?? code;
}

const regionNames = typeof Intl.DisplayNames === "function"
  ? new Intl.DisplayNames(["ru"], { type: "region" })
  : undefined;

export function explicitFlag(name: string): Country | undefined {
  const match = name.match(flagPair);
  if (!match) return undefined;

  const code = [...match[0]]
    .map((letter) => String.fromCharCode(letter.codePointAt(0)! - REGIONAL_A + 65))
    .join("");
  const label = name.replace(flagPairsWithSpace, "").trim();
  return { code, label: label || countryName(code) };
}

export function countryOf(name: string): Country {
  const explicit = explicitFlag(name);
  if (explicit) return explicit;

  const lower = name.toLowerCase();
  const found = KEYWORDS.find(([, words]) => words.some((w) => lower.includes(w)));
  // «uk» и «us» слишком короткие для поиска подстрокой — проверяем как слова.
  const word = lower.match(/\b(uk|us|de|nl|fi)\b/)?.[1]?.toUpperCase();
  return { code: found?.[0] ?? (word === "UK" ? "GB" : word) ?? "", label: name.trim() };
}

/** Стабильный цвет бейджа по коду страны. */
export function badgeHue(code: string): number {
  let h = 0;
  for (const c of code) h = (h * 31 + c.charCodeAt(0)) % 360;
  return h;
}
