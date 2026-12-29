import { useCallback, useEffect, useRef, useState } from 'react';

/** Fetch something from the backend; `reload` fetches again. */
export function useLoad<T>(fetch: () => Promise<T>) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const fetchRef = useRef(fetch);
  const latest = useRef(0);

  const reload = useCallback(async () => {
    const request = ++latest.current;
    try {
      const result = await fetchRef.current();
      if (request !== latest.current) return;
      setData(result);
      setError(null);
    } catch (e) {
      if (request === latest.current) setError(String(e));
    }
  }, []);

  useEffect(() => { void reload(); }, [reload]);

  return { data, setData, error, reload };
}
