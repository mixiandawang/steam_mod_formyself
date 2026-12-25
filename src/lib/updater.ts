import { useCallback, useEffect, useRef, useState } from 'react';
import { relaunch } from '@tauri-apps/plugin-process';
import { check, type Update } from '@tauri-apps/plugin-updater';
import { formatErrorMessage, isTauriRuntime } from './tauri';
import type { AppUpdateState } from '../types/contracts';

export const GITHUB_REPO_SLUG = 'ZerosSyrex/SWorkshop-Downloader';
export const GITHUB_RELEASES_URL = `https://github.com/${GITHUB_REPO_SLUG}/releases/latest`;

const INITIAL_STATE: AppUpdateState = {
  status: 'idle',
  availableVersion: null,
  releaseNotes: null,
  releaseDate: null,
  downloadedBytes: 0,
  totalBytes: 0,
  percent: 0,
  errorMessage: null,
  bannerDismissed: false,
};

export function useAppUpdater() {
  const [state, setState] = useState<AppUpdateState>(INITIAL_STATE);
  const pendingUpdateRef = useRef<Update | null>(null);
  const busyRef = useRef(false);

  const releasePendingUpdate = useCallback(async () => {
    const existing = pendingUpdateRef.current;
    pendingUpdateRef.current = null;
    if (existing) {
      try {
        await existing.close();
      } catch {
        // Ignore cleanup errors on already-consumed handle
      }
    }
  }, []);

  useEffect(() => {
    return () => {
      void releasePendingUpdate();
    };
  }, [releasePendingUpdate]);

  const checkForUpdate = useCallback(
    async (silent = false): Promise<{ found: boolean; version?: string; error?: string }> => {
      if (!isTauriRuntime() || busyRef.current) {
        return { found: false };
      }
      busyRef.current = true;
      if (!silent) {
        setState((prev) => ({
          ...prev,
          status: 'checking',
          errorMessage: null,
        }));
      }

      try {
        const update = await check();
        await releasePendingUpdate();

        if (update) {
          pendingUpdateRef.current = update;
          setState({
            status: 'available',
            availableVersion: update.version,
            releaseNotes: update.body ?? null,
            releaseDate: update.date ?? null,
            downloadedBytes: 0,
            totalBytes: 0,
            percent: 0,
            errorMessage: null,
            bannerDismissed: false,
          });
          return { found: true, version: update.version };
        }

        setState((prev) => ({
          ...prev,
          status: silent ? prev.status : 'up_to_date',
          availableVersion: null,
          releaseNotes: null,
          releaseDate: null,
          errorMessage: null,
        }));
        return { found: false };
      } catch (err) {
        const message = formatErrorMessage(err);
        if (!silent) {
          setState((prev) => ({
            ...prev,
            status: 'error',
            errorMessage: message,
          }));
        }
        return { found: false, error: message };
      } finally {
        busyRef.current = false;
      }
    },
    [releasePendingUpdate],
  );

  const installUpdate = useCallback(async (): Promise<{ ok: boolean; error?: string }> => {
    if (!isTauriRuntime() || busyRef.current) {
      return { ok: false };
    }
    let target = pendingUpdateRef.current;
    if (!target) {
      const checked = await checkForUpdate(false);
      if (!checked.found) {
        return { ok: false, error: checked.error };
      }
      target = pendingUpdateRef.current;
    }
    if (!target) {
      return { ok: false };
    }

    busyRef.current = true;
    let downloaded = 0;
    let total = 0;

    setState((prev) => ({
      ...prev,
      status: 'downloading',
      downloadedBytes: 0,
      totalBytes: 0,
      percent: 0,
      errorMessage: null,
      bannerDismissed: false,
    }));

    try {
      await target.downloadAndInstall((event) => {
        if (event.event === 'Started') {
          total = event.data.contentLength ?? 0;
          setState((prev) => ({
            ...prev,
            status: 'downloading',
            totalBytes: total,
            downloadedBytes: 0,
            percent: 0,
          }));
        } else if (event.event === 'Progress') {
          downloaded += event.data.chunkLength;
          const pct = total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : 0;
          setState((prev) => ({
            ...prev,
            status: 'downloading',
            downloadedBytes: downloaded,
            totalBytes: total,
            percent: pct,
          }));
        } else if (event.event === 'Finished') {
          setState((prev) => ({
            ...prev,
            status: 'installing',
            downloadedBytes: total > 0 ? total : downloaded,
            percent: 100,
          }));
        }
      });

      pendingUpdateRef.current = null;
      await relaunch();
      return { ok: true };
    } catch (err) {
      const message = formatErrorMessage(err);
      setState((prev) => ({
        ...prev,
        status: 'error',
        errorMessage: message,
      }));
      return { ok: false, error: message };
    } finally {
      busyRef.current = false;
    }
  }, [checkForUpdate]);

  const dismissBanner = useCallback(() => {
    setState((prev) => ({ ...prev, bannerDismissed: true }));
  }, []);

  return {
    state,
    checkForUpdate,
    installUpdate,
    dismissBanner,
  };
}
