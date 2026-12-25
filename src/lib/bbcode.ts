/**
 * Steam Workshop descriptions use a BBCode variant, not HTML. This module parses the
 * subset that actually appears in Workshop pages and tolerates malformed markup the same
 * way Steam does: a tag left unclosed stays effective until the end of the text.
 */

export type BbNode =
  | { type: 'text'; text: string }
  | { type: 'bold' | 'italic' | 'underline' | 'strike' | 'code' | 'spoiler' | 'quote'; children: BbNode[] }
  | { type: 'heading'; level: 1 | 2 | 3; children: BbNode[] }
  | { type: 'link'; href: string; children: BbNode[] }
  | { type: 'image'; src: string }
  | { type: 'list'; ordered: boolean; items: BbNode[][] }
  | { type: 'rule' };

type ContainerNode = Extract<BbNode, { children: BbNode[] }>;

const SIMPLE_TAGS: Record<string, ContainerNode['type']> = {
  b: 'bold',
  strong: 'bold',
  i: 'italic',
  em: 'italic',
  u: 'underline',
  s: 'strike',
  strike: 'strike',
  del: 'strike',
  code: 'code',
  spoiler: 'spoiler',
  quote: 'quote',
};

const HEADING_TAGS: Record<string, 1 | 2 | 3> = { h1: 1, h2: 2, h3: 3 };

/** Tags that are parsed away but carry no visual meaning for us. */
const IGNORED_TAGS = new Set([
  'table', 'tr', 'th', 'td', 'left', 'right', 'center', 'previewyoutube', 'video', 'hr',
]);

const IMAGE_LIMIT = 12;

function isSafeUrl(value: string): boolean {
  return /^https?:\/\//i.test(value.trim());
}

function findClosing(text: string, tag: string, from: number): number {
  return text.toLowerCase().indexOf(`[/${tag}]`, from);
}

/** Splits a list body on `[*]` markers, keeping nested tags intact. */
function splitListItems(body: string): string[] {
  const parts = body.split(/\[\*\]/i);
  return parts.map((part) => part.trim()).filter((part) => part.length > 0);
}

function parseInto(text: string, depth: number): BbNode[] {
  if (depth > 12) {
    return [{ type: 'text', text }];
  }

  const nodes: BbNode[] = [];
  let buffer = '';
  let cursor = 0;

  const flush = () => {
    if (buffer) {
      nodes.push({ type: 'text', text: buffer });
      buffer = '';
    }
  };

  while (cursor < text.length) {
    const open = text.indexOf('[', cursor);
    if (open < 0) {
      buffer += text.slice(cursor);
      break;
    }
    buffer += text.slice(cursor, open);

    // [noparse]…[/noparse] stays literal.
    const noparseEnd = text.toLowerCase().indexOf('[noparse]', open) === open
      ? findClosing(text, 'noparse', open + 9)
      : -1;
    if (noparseEnd >= 0) {
      flush();
      nodes.push({ type: 'text', text: text.slice(open + 9, noparseEnd) });
      cursor = noparseEnd + '[/noparse]'.length;
      continue;
    }

    const close = text.indexOf(']', open);
    if (close < 0) {
      buffer += text.slice(open);
      break;
    }

    const rawTag = text.slice(open + 1, close).trim();
    const tagName = rawTag.split('=')[0].trim().toLowerCase();
    const tagValue = rawTag.includes('=') ? rawTag.slice(rawTag.indexOf('=') + 1).trim() : '';

    if (!tagName) {
      buffer += '[]';
      cursor = close + 1;
      continue;
    }

    // Self-closing / standalone tags.
    if (tagName === 'hr' || tagName === '*') {
      flush();
      if (tagName === 'hr') nodes.push({ type: 'rule' });
      cursor = close + 1;
      continue;
    }

    if (tagName === 'img') {
      const end = findClosing(text, 'img', close + 1);
      const src = end >= 0 ? text.slice(close + 1, end).trim() : tagValue;
      if (isSafeUrl(src)) {
        flush();
        nodes.push({ type: 'image', src });
      }
      cursor = end >= 0 ? end + '[/img]'.length : close + 1;
      continue;
    }

    if (tagName === 'url') {
      const end = findClosing(text, 'url', close + 1);
      const href = tagValue || (end >= 0 ? text.slice(close + 1, end).trim() : '');
      if (end >= 0 && isSafeUrl(href)) {
        flush();
        nodes.push({ type: 'link', href, children: parseInto(text.slice(close + 1, end), depth + 1) });
        cursor = end + '[/url]'.length;
        continue;
      }
      if (isSafeUrl(tagValue)) {
        flush();
        nodes.push({
          type: 'link',
          href: tagValue,
          children: [{ type: 'text', text: tagValue }],
        });
      }
      cursor = end >= 0 ? end + '[/url]'.length : close + 1;
      continue;
    }

    if (tagName === 'list' || tagName === 'olist') {
      const end = findClosing(text, tagName, close + 1);
      if (end >= 0) {
        const body = text.slice(close + 1, end);
        flush();
        nodes.push({
          type: 'list',
          ordered: tagName === 'olist',
          items: splitListItems(body).map((item) => parseInto(item, depth + 1)),
        });
        cursor = end + `[/${tagName}]`.length;
        continue;
      }
    }

    if (SIMPLE_TAGS[tagName] || HEADING_TAGS[tagName]) {
      const end = findClosing(text, tagName, close + 1);
      if (end >= 0) {
        flush();
        const children = parseInto(text.slice(close + 1, end), depth + 1);
        if (HEADING_TAGS[tagName]) {
          nodes.push({ type: 'heading', level: HEADING_TAGS[tagName], children });
        } else {
          nodes.push({ type: SIMPLE_TAGS[tagName], children } as ContainerNode);
        }
        cursor = end + `[/${tagName}]`.length;
        continue;
      }
      // Unclosed tag: Steam keeps it effective until the end of the text.
      flush();
      const children = parseInto(text.slice(close + 1), depth + 1);
      if (HEADING_TAGS[tagName]) {
        nodes.push({ type: 'heading', level: HEADING_TAGS[tagName], children });
      } else {
        nodes.push({ type: SIMPLE_TAGS[tagName], children } as ContainerNode);
      }
      cursor = text.length;
      continue;
    }

    if (IGNORED_TAGS.has(tagName) || rawTag.startsWith('/')) {
      // Unknown or closing-only tags are dropped, but their text content is kept.
      cursor = close + 1;
      continue;
    }

    // Unknown opening tag: keep the literal text so nothing silently disappears.
    buffer += text.slice(open, close + 1);
    cursor = close + 1;
  }

  flush();
  return nodes;
}

export function parseBbcode(source: string): BbNode[] {
  const normalized = source.replace(/\r\n/g, '\n').trim();
  if (!normalized) return [];
  const nodes = parseInto(normalized, 0);
  return limitImages(nodes, { remaining: IMAGE_LIMIT });
}

function limitImages(nodes: BbNode[], budget: { remaining: number }): BbNode[] {
  const out: BbNode[] = [];
  for (const node of nodes) {
    if (node.type === 'image') {
      if (budget.remaining > 0) {
        budget.remaining -= 1;
        out.push(node);
      }
      continue;
    }
    if ('children' in node) {
      out.push({ ...node, children: limitImages(node.children, budget) } as BbNode);
      continue;
    }
    if (node.type === 'list') {
      out.push({ ...node, items: node.items.map((item) => limitImages(item, budget)) });
      continue;
    }
    out.push(node);
  }
  return out;
}

/** Flattens BBCode to readable plain text (used for machine translation). */
export function bbcodeToPlain(source: string): string {
  const walk = (nodes: BbNode[]): string =>
    nodes
      .map((node) => {
        if (node.type === 'text') return node.text;
        if (node.type === 'rule') return '\n';
        if (node.type === 'image') return '';
        if (node.type === 'list') {
          return node.items
            .map((item) => `• ${walk(item).replace(/\s+/g, ' ').trim()}`)
            .join('\n');
        }
        if (node.type === 'link') {
          const label = walk(node.children).trim();
          return label && label !== node.href ? `${label} (${node.href})` : node.href;
        }
        return walk(node.children);
      })
      .join('');

  return walk(parseBbcode(source))
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}
