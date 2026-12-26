import { useEffect, useMemo, useState } from "react";
import { startAbortablePolling } from "../sessionPolling";
import { getStorageOpening, isOpeningSettled, storageNotices, type StorageNotice, type StorageOpening } from "../storageNotices";

/** Shows once per opening what the switch to the database left behind. */
export default function StorageNotices({ backendUrl }: Readonly<{ backendUrl: string }>) {
  const [opening, setOpening] = useState<StorageOpening | null>(null);
  const [dismissed, setDismissed] = useState<ReadonlySet<StorageNotice["key"]>>(new Set());
  useEffect(() => {
    const poller = startAbortablePolling(async signal => {
      const next = await getStorageOpening(backendUrl, signal);
      if (signal.aborted) return;
      setOpening(next);
      if (isOpeningSettled(next)) poller.stop();
    }, 2_000);
    return () => poller.stop();
  }, [backendUrl]);
  const notices = useMemo(() => storageNotices(opening).filter(notice => !dismissed.has(notice.key)), [opening, dismissed]);
  return <>
    {notices.map(notice => <div key={notice.key} role="status" className="storage-notice" data-storage-notice={notice.key}>
      <p>{notice.message}</p>
      {notice.items.length > 0 && <details>
        <summary>Show paths</summary>
        <ul>{notice.items.map(item => <li key={item}>{item}</li>)}</ul>
      </details>}
      <button type="button" onClick={() => setDismissed(current => new Set(current).add(notice.key))}>Dismiss</button>
    </div>)}
  </>;
}
