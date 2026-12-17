import type { AppLanguage } from '../api/types';
import { en, type TranslationKey } from './en';
import { ru } from './ru';

export type ResolvedLocale = 'en' | 'ru';
export type { TranslationKey };

let activeLocale: ResolvedLocale = 'en';

export function resolveLocale(setting: AppLanguage): ResolvedLocale {
  if (setting === 'en' || setting === 'ru') {
    return setting;
  }
  const lang =
    typeof navigator !== 'undefined' ? (navigator.languages?.[0] || navigator.language || 'en').toLowerCase() : 'en';
  return lang.startsWith('ru') ? 'ru' : 'en';
}

export function setLanguage(setting: AppLanguage): boolean {
  const next = resolveLocale(setting);
  const changed = next !== activeLocale;
  activeLocale = next;
  if (typeof document !== 'undefined' && document.documentElement) {
    document.documentElement.lang = next;
  }
  return changed;
}

export function getLocale(): ResolvedLocale {
  return activeLocale;
}

export function t(key: TranslationKey, params?: Record<string, string | number>): string {
  const dict = activeLocale === 'ru' ? ru : en;
  let text: string = dict[key] ?? en[key];
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      text = text.split(`{${k}}`).join(String(v));
    }
  }
  return text;
}

export function pluralRu(n: number, one: string, few: string, many: string): string {
  const abs = Math.abs(n);
  const mod10 = abs % 10;
  const mod100 = abs % 100;
  if (mod10 === 1 && mod100 !== 11) return one;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return few;
  return many;
}

export function pluralForm(n: number, oneKey: TranslationKey, fewKey: TranslationKey, manyKey: TranslationKey): string {
  if (activeLocale === 'ru') {
    return pluralRu(n, t(oneKey), t(fewKey), t(manyKey));
  }
  return Math.abs(n) === 1 ? t(oneKey) : t(manyKey);
}

export function formatDeviceUnit(count: number): string {
  return pluralForm(count, 'unit.device.one', 'unit.device.few', 'unit.device.many');
}

export function formatFileUnit(count: number): string {
  return pluralForm(count, 'unit.file.one', 'unit.file.few', 'unit.file.many');
}

export function formatFileGenUnit(count: number): string {
  return pluralForm(count, 'unit.fileGen.one', 'unit.fileGen.few', 'unit.fileGen.many');
}

export function formatItemUnit(count: number): string {
  return pluralForm(count, 'unit.item.one', 'unit.item.few', 'unit.item.many');
}

export function formatMinuteUnit(count: number): string {
  return pluralForm(count, 'unit.minute.one', 'unit.minute.few', 'unit.minute.many');
}

export function formatPairedUnit(count: number): string {
  return pluralForm(count, 'unit.paired.one', 'unit.paired.few', 'unit.paired.many');
}

export function formatChangeUnit(count: number): string {
  return pluralForm(count, 'unit.change.one', 'unit.change.few', 'unit.change.many');
}

// Initialize active locale at module load from system language
setLanguage('system');
