import type { CSSProperties, ReactNode } from 'react';
import { useMemo } from 'react';
import { useI18n } from '../i18n';
import { openExternalUrl } from '../lib/tauri';
import { parseBbcode, type BbNode } from '../lib/bbcode';

export interface BbcodeProps {
  source: string;
  /** Extra styles for the wrapper. */
  style?: CSSProperties;
  className?: string;
}

const headingSizes: Record<1 | 2 | 3, number> = { 1: 15, 2: 13.5, 3: 12.5 };

/**
 * Workshop descriptions are remote content, so only plain web links may become clickable.
 * `javascript:`, `data:`, `file:`, custom schemes and scheme-less strings are rejected.
 */
function safeHref(raw: string): string | null {
  const value = raw.trim();
  if (!/^https?:\/\//i.test(value)) return null;
  try {
    const parsed = new URL(value);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.href : null;
  } catch {
    return null;
  }
}

function renderNodes(nodes: BbNode[], spoilerLabel: string): ReactNode[] {
  return nodes.map((node, index) => {
    switch (node.type) {
      case 'text':
        return <span key={index}>{node.text}</span>;
      case 'bold':
        return <strong key={index}>{renderNodes(node.children, spoilerLabel)}</strong>;
      case 'italic':
        return <em key={index}>{renderNodes(node.children, spoilerLabel)}</em>;
      case 'underline':
        return (
          <span key={index} style={{ textDecoration: 'underline' }}>
            {renderNodes(node.children, spoilerLabel)}
          </span>
        );
      case 'strike':
        return <s key={index}>{renderNodes(node.children, spoilerLabel)}</s>;
      case 'heading':
        return (
          <div
            key={index}
            style={{
              fontWeight: 650,
              fontSize: headingSizes[node.level],
              margin: index === 0 ? '0 0 4px' : '10px 0 4px',
              color: 'var(--text-primary)',
            }}
          >
            {renderNodes(node.children, spoilerLabel)}
          </div>
        );
      case 'link':
        // Untrusted hrefs stay plain text; only http(s) links render as anchors.
        if (!safeHref(node.href)) {
          return <span key={index}>{renderNodes(node.children, spoilerLabel)}</span>;
        }
        return (
          <a
            key={index}
            href={safeHref(node.href) ?? undefined}
            title={node.href}
            onClick={(event) => {
              event.preventDefault();
              const href = safeHref(node.href);
              if (!href) return;
              void openExternalUrl(href).catch(() => undefined);
            }}
            style={{ color: 'var(--accent-steel)', textDecoration: 'underline', cursor: 'pointer' }}
          >
            {renderNodes(node.children, spoilerLabel)}
          </a>
        );
      case 'image':
        return (
          <img
            key={index}
            src={node.src}
            alt=""
            loading="lazy"
            style={{
              display: 'block',
              maxWidth: '100%',
              margin: '6px 0',
              borderRadius: 'var(--radius-md)',
              border: '1px solid var(--border-subtle)',
            }}
          />
        );
      case 'list':
        return node.ordered ? (
          <ol key={index} style={{ margin: '4px 0', paddingLeft: 20 }}>
            {node.items.map((item, itemIndex) => (
              <li key={itemIndex}>{renderNodes(item, spoilerLabel)}</li>
            ))}
          </ol>
        ) : (
          <ul key={index} style={{ margin: '4px 0', paddingLeft: 20 }}>
            {node.items.map((item, itemIndex) => (
              <li key={itemIndex}>{renderNodes(item, spoilerLabel)}</li>
            ))}
          </ul>
        );
      case 'code':
        return (
          <pre
            key={index}
            className="font-mono"
            style={{
              margin: '6px 0',
              padding: 8,
              fontSize: 11,
              overflowX: 'auto',
              borderRadius: 'var(--radius-sm)',
              backgroundColor: 'var(--bg-elevated, var(--bg-input))',
              border: '1px solid var(--border-subtle)',
            }}
          >
            {renderNodes(node.children, spoilerLabel)}
          </pre>
        );
      case 'spoiler':
        return (
          <details key={index} style={{ margin: '4px 0' }}>
            <summary style={{ cursor: 'pointer', color: 'var(--accent-steel)', fontSize: 11.5 }}>
              {spoilerLabel}
            </summary>
            <div style={{ paddingLeft: 10, borderLeft: '2px solid var(--border-subtle)' }}>
              {renderNodes(node.children, spoilerLabel)}
            </div>
          </details>
        );
      case 'quote':
        return (
          <blockquote
            key={index}
            style={{
              margin: '6px 0',
              padding: '4px 0 4px 10px',
              borderLeft: '2px solid var(--accent-steel)',
              color: 'var(--text-secondary)',
            }}
          >
            {renderNodes(node.children, spoilerLabel)}
          </blockquote>
        );
      case 'rule':
        return (
          <hr
            key={index}
            style={{ border: 'none', borderTop: '1px solid var(--border-subtle)', margin: '8px 0' }}
          />
        );
      default:
        return null;
    }
  });
}

export function Bbcode({ source, style, className }: BbcodeProps) {
  const { t } = useI18n();
  const nodes = useMemo(() => parseBbcode(source), [source]);
  if (nodes.length === 0) return null;

  return (
    <div
      className={className}
      style={{
        whiteSpace: 'pre-wrap',
        wordBreak: 'break-word',
        lineHeight: 1.55,
        ...style,
      }}
    >
      {renderNodes(nodes, t.browser.spoilerShow)}
    </div>
  );
}
