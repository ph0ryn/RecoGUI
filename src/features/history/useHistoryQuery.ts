import { useEffect, useMemo, useRef, useState } from "react";

import { recoBridge } from "../../gateways/recoGateway";

import type { EngineSnapshot, HistoryPage, HistoryQuery } from "../../shared/types";

interface QueryResult {
  identity: object;
  ids: string[];
  nextCursor?: string;
  loading: boolean;
}

function requestPage(query: HistoryQuery): Promise<HistoryPage> {
  if (query.query?.trim()) {
    return recoBridge.searchHistory(query);
  }

  return recoBridge.listHistory(query);
}

/** Query membership/order/cursors are independent from the versioned entity cache. */
export function useHistoryQuery(
  query: Omit<HistoryQuery, "cursor">,
  snapshot: EngineSnapshot | undefined,
  handlers: {
    onError: (append: boolean) => void;
    onPage: (page: HistoryPage) => void;
  },
) {
  const [revision, setRevision] = useState(0);
  const { inputKind, status, sort, query: text, limit } = query;
  const identity = useMemo(
    () => ({ inputKind, limit, query: text, revision, snapshot, sort, status }),
    [inputKind, status, sort, text, limit, snapshot, revision],
  );
  const currentIdentity = useRef(identity);
  const callbacks = useRef(handlers);
  const pendingPage = useRef<object | undefined>(undefined);
  const mounted = useRef(false);
  const [result, setResult] = useState<QueryResult>();

  currentIdentity.current = identity;
  callbacks.current = handlers;

  useEffect(() => {
    if (!snapshot) {
      return;
    }

    let disposed = false;
    const timer = window.setTimeout(() => {
      const input = { inputKind, limit, query: text, sort, status };
      const request = requestPage(input);

      void request
        .then((page) => {
          if (disposed || currentIdentity.current !== identity) {
            return;
          }

          callbacks.current.onPage(page);

          setResult({
            identity,
            ids: page.items.map(({ id }) => id),
            loading: false,
            nextCursor: page.nextCursor,
          });
        })
        .catch(() => {
          if (disposed || currentIdentity.current !== identity) {
            return;
          }

          callbacks.current.onError(false);
          setResult({ identity, ids: [], loading: false });
        });
    }, 300);

    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, [identity, snapshot, text]);

  let current: QueryResult | undefined = undefined;
  let ids: string[] = [];

  if (result?.identity === identity) {
    current = result;
    ids = result.ids;
  } else if (!text?.trim() && !inputKind && !status && sort === "newest") {
    // Paint the default snapshot immediately, but never use its cursor for another query.
    ids = snapshot?.sessions.map(({ id }) => id) ?? [];
  }

  async function loadMore(): Promise<void> {
    if (!current?.nextCursor || current.loading || pendingPage.current === identity) {
      return;
    }

    pendingPage.current = identity;
    setResult({ ...current, loading: true });

    try {
      const input = { ...query, cursor: current.nextCursor };
      const page = await requestPage(input);

      if (!mounted.current || currentIdentity.current !== identity) {
        return;
      }

      callbacks.current.onPage(page);

      setResult({
        identity,
        ids: [...new Set([...current.ids, ...page.items.map(({ id }) => id)])],
        loading: false,
        nextCursor: page.nextCursor,
      });
    } catch {
      if (mounted.current && currentIdentity.current === identity) {
        callbacks.current.onError(true);
        setResult({ ...current, loading: false });
      }
    } finally {
      if (pendingPage.current === identity) {
        pendingPage.current = undefined;
      }
    }
  }

  useEffect(() => {
    mounted.current = true;

    return () => {
      mounted.current = false;
    };
  }, []);

  return {
    ids,
    isLoading: !current || current.loading,
    loadMore,
    nextCursor: current?.nextCursor,
    refresh: () => setRevision((value) => value + 1),
  };
}
