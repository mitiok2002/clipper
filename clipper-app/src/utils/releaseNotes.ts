import { escapeHtml } from './dom';

export type ReleaseNoteCategory = 'added' | 'changed' | 'fixed' | 'security' | 'removed' | 'other';

export interface ReleaseNoteItem {
  category: ReleaseNoteCategory;
  title: string;
  description: string;
}

export interface ReleaseNoteSection {
  category: ReleaseNoteCategory;
  items: ReleaseNoteItem[];
}

export interface ParsedReleaseNotes {
  sections: ReleaseNoteSection[];
  flatItems: ReleaseNoteItem[];
}

function stripMarkdownText(raw: string): string {
  return raw
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/(^|\s)\*([^*\s][^*]*?)\*(?=\s|$|[.,;:!?])/g, '$1$2')
    .replace(/\s+/g, ' ')
    .trim();
}

function categorizeHeading(heading: string): ReleaseNoteCategory {
  const normalized = stripMarkdownText(heading).toLowerCase();
  if (normalized === 'added' || normalized === 'new') return 'added';
  if (normalized === 'changed' || normalized === 'updated' || normalized === 'improved') return 'changed';
  if (normalized === 'fixed' || normalized === 'bug fixes') return 'fixed';
  if (normalized === 'security') return 'security';
  if (normalized === 'removed') return 'removed';
  return 'other';
}

export function parseReleaseNotes(notes: string | null | undefined, version?: string | null): ParsedReleaseNotes {
  const trimmed = notes?.trim() ?? '';
  if (!trimmed) {
    return { sections: [], flatItems: [] };
  }

  const cleanVersion = (version ?? '').trim().replace(/^v/i, '');
  if (cleanVersion && trimmed.toLowerCase() === `clipper v${cleanVersion.toLowerCase()}`) {
    return { sections: [], flatItems: [] };
  }

  const sections: ReleaseNoteSection[] = [];
  const ensureSection = (category: ReleaseNoteCategory): ReleaseNoteSection => {
    const existing = sections.find((s) => s.category === category);
    if (existing) return existing;
    const created: ReleaseNoteSection = { category, items: [] };
    sections.push(created);
    return created;
  };

  let currentSection: ReleaseNoteSection | null = null;
  let currentItem: ReleaseNoteItem | null = null;

  for (const rawLine of trimmed.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) {
      currentItem = null;
      continue;
    }

    const headingMatch = line.match(/^#{2,4}\s+(.+)$/);
    if (headingMatch) {
      currentItem = null;
      currentSection = ensureSection(categorizeHeading(headingMatch[1]));
      continue;
    }

    const bulletMatch = line.match(/^[-*]\s+(.+)$/);
    if (bulletMatch) {
      const section: ReleaseNoteSection = currentSection ?? ensureSection('other');
      currentSection = section;
      const body = bulletMatch[1].trim();
      const boldMatch = body.match(/^\*\*([^*]+?)\*\*[:\s]+(.+)$/);
      let title: string;
      let description: string;
      if (boldMatch) {
        title = stripMarkdownText(boldMatch[1]).replace(/:\s*$/, '').trim();
        description = boldMatch[2].trim();
      } else {
        title = stripMarkdownText(body);
        description = '';
      }
      if (title) {
        const item: ReleaseNoteItem = { category: section.category, title, description };
        section.items.push(item);
        currentItem = item;
      }
      continue;
    }

    if (currentItem) {
      currentItem.description = currentItem.description ? `${currentItem.description} ${line}` : line;
    } else {
      const section: ReleaseNoteSection = currentSection ?? ensureSection('other');
      currentSection = section;
      const title = stripMarkdownText(line);
      if (title) {
        const item: ReleaseNoteItem = { category: section.category, title, description: '' };
        section.items.push(item);
        currentItem = item;
      }
    }
  }

  const nonEmptySections = sections.filter((s) => s.items.length > 0);
  return {
    sections: nonEmptySections,
    flatItems: nonEmptySections.flatMap((s) => s.items),
  };
}

export function formatInlineMarkdown(raw: string): string {
  return raw
    .split(/(`[^`]+`)/g)
    .map((part) => {
      if (part.startsWith('`') && part.endsWith('`') && part.length >= 2) {
        return `<code class="release-notes-code">${escapeHtml(part.slice(1, -1))}</code>`;
      }
      return escapeHtml(part).replace(/\*\*([^*]+)\*\*/g, '<strong class="release-notes-strong">$1</strong>');
    })
    .join('');
}

export function formatReleaseDate(pubDate: string | null | undefined, locale: 'en' | 'ru'): string | null {
  if (!pubDate) return null;
  const date = new Date(pubDate);
  if (Number.isNaN(date.getTime())) return null;
  return new Intl.DateTimeFormat(locale === 'ru' ? 'ru-RU' : 'en-US', {
    day: 'numeric',
    month: 'short',
    year: 'numeric',
  }).format(date);
}

export function buildGitHubReleaseUrl(version: string | null | undefined): string {
  const clean = (version ?? '').trim().replace(/^v/i, '');
  if (/^[0-9A-Za-z._+-]+$/.test(clean)) {
    return `https://github.com/mitiok2002/clipper/releases/tag/v${encodeURIComponent(clean)}`;
  }
  return 'https://github.com/mitiok2002/clipper/releases/latest';
}
