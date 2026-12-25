import { useEffect, useState } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { isTauriRuntime, listGameIconFiles } from '../lib/tauri';

export interface GameIconProps {
  /** 0 disables the Steam CDN and jumps straight to the local file / initial letter. */
  appId: number;
  name: string;
  /** Game folder: searched for logo.png / icon.png / *.ico after the CDN fails. */
  gameRoot?: string;
  letterSize?: number;
}

function steamCdnSources(appId: number): string[] {
  if (!Number.isFinite(appId) || appId <= 0) return [];
  const base = `https://cdn.cloudflare.steamstatic.com/steam/apps/${appId}`;
  return [`${base}/header.jpg`, `${base}/capsule_616x353.jpg`, `${base}/logo.png`];
}

/**
 * Game art for a Steam AppID: CDN header → capsule → logo, then a local icon file
 * from the game folder, then the first letter. Fills its container, so the caller
 * owns the box size, radius and border.
 */
export function GameIcon({ appId, name, gameRoot, letterSize = 20 }: GameIconProps) {
  const cdnSources = steamCdnSources(appId);
  const cdnCount = cdnSources.length;

  const [level, setLevel] = useState(0);
  const [localUrl, setLocalUrl] = useState<string | null>(null);
  const [localLookedUp, setLocalLookedUp] = useState(false);

  useEffect(() => {
    setLevel(0);
    setLocalUrl(null);
    setLocalLookedUp(false);
  }, [appId, gameRoot]);

  const cdnExhausted = level >= cdnCount;

  useEffect(() => {
    if (!cdnExhausted || localLookedUp) return;
    setLocalLookedUp(true);
    const root = gameRoot?.trim();
    if (!root) return;
    let cancelled = false;
    void (async () => {
      try {
        const files = await listGameIconFiles(root);
        if (cancelled || files.length === 0) return;
        setLocalUrl(isTauriRuntime() ? convertFileSrc(files[0]) : files[0]);
      } catch {
        // Fall through to the initial letter.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [cdnExhausted, localLookedUp, gameRoot]);

  const src = cdnExhausted ? localUrl : cdnSources[level];

  const handleError = () => {
    if (!cdnExhausted) {
      setLevel((prev) => prev + 1);
      return;
    }
    // A broken local icon must not loop: drop it and show the letter.
    setLocalUrl(null);
    setLocalLookedUp(true);
  };

  if (src) {
    return (
      <img
        src={src}
        alt=""
        loading="lazy"
        style={{ width: '100%', height: '100%', objectFit: 'cover', display: 'block' }}
        onError={handleError}
      />
    );
  }

  return (
    <span style={{ fontWeight: 700, fontSize: letterSize, color: 'var(--text-muted)' }}>
      {(name.trim() || '?').slice(0, 1).toUpperCase()}
    </span>
  );
}
