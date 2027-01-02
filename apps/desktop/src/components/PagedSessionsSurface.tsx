import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent, RefObject, UIEvent } from "react";
import { SessionActionMenu, organizationActions, changedMessage } from "./SessionContextMenu";
import HarnessIcon from "./HarnessIcon";
import { negotiatedSessionReadBase, type SessionReadBinding } from "../pagedSessionReads.ts";
import {
  createPagedSessionsController,
  type PagedMutationError,
  type PagedSessionActionRequest,
  type PagedSessionResumeRequest,
  type PagedSessionsSnapshot,
} from "../pagedSessionsController.ts";
import {
  projectPagedSessionsList,
  projectSelectedSessionDetail,
  resolveKeyboardNavigationTarget,
  type PagedSelectedDetailView,
  type PagedSessionRowItem,
  type PagedSessionsListView,
  type ResourceStatusView,
} from "../pagedSessionsViewModel.ts";
import {
  computeVirtualWindow,
  DEFAULT_PAGED_OVERSCAN,
  DEFAULT_PAGED_ROW_HEIGHT,
  sanitizeVirtualRowHeight,
  sanitizeVirtualViewportHeight,
  scrollOffsetForRowIndex,
} from "../pagedSessionsVirtualWindow.ts";
import {
  actionPreconditionFromSummary,
  type SessionDetail,
  classifyPagedStorageError,
  formatActionPreconditionToken,
  type PagedHistoryQuery,
  type PagedHistoryQueryInput,
  type PagedHistoryStateFilter,
  type PagedSessionAction,
  type PagedSessionActionPrecondition,
} from "../pagedSessionWire.ts";

const STATE_FILTERS: readonly { value: PagedHistoryStateFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "active", label: "Active" },
  { value: "closed", label: "Closed" },
  { value: "archived", label: "Archived" },
];

const ACTION_PENDING_LABELS: Record<PagedSessionAction, string> = {
  close: "Closing…",
  archive: "Archiving…",
  restore: "Restoring…",
  delete: "Deleting…",
  favorite: "Favoriting…",
  unfavorite: "Updating…",
};

const DEFAULT_VIEWPORT_HEIGHT = 320;

type PagedController = NonNullable<ReturnType<typeof createPagedSessionsController>>;
export type ReadyDetailView = Extract<PagedSelectedDetailView, { status: "ready" }>;

function pendingBadgeText(row: PagedSessionRowItem): string | null {
  if (row.pendingAction) return ACTION_PENDING_LABELS[row.pendingAction.action];
  if (row.pendingResume) return "Resuming…";
  return null;
}

function optionDomId(prefix: string, id: string): string {
  return `${prefix}-opt-${id}`;
}

export function preconditionFromDetailView(
  detailView: PagedSelectedDetailView | null,
): PagedSessionActionPrecondition | null {
  if (!detailView || detailView.status !== "ready") return null;
  const base = {
    id: detailView.id,
    createdAt: detailView.createdAt,
    organizationRevision: detailView.organization.revision,
    state: detailView.organization.state,
  };
  return { ...base, token: formatActionPreconditionToken(base) };
}

function preDispatchMutationError(
  id: string,
  createdAt: string | undefined,
  operation: PagedSessionAction | "resume",
  error: unknown,
): PagedMutationError {
  const notice = classifyPagedStorageError(error);
  const message = error instanceof Error && error.message.trim().length > 0
    ? error.message
    : notice.message;
  return {
    id,
    ...(createdAt !== undefined ? { createdAt } : {}),
    operation,
    notice: { ...notice, message },
  };
}

function resolveDetailActionState(
  detailView: ReadyDetailView,
  canRunAction: boolean,
  canRunResume: boolean,
) {
  const orgState = detailView.organization.state;
  const idle = !detailView.pendingAction && !detailView.pendingResume;
  const actionReady = canRunAction && idle && detailView.actions.sessionActionToken !== null;
  return {
    orgState,
    canArchive: actionReady && orgState === "closed",
    canRestore: actionReady && orgState === "archived",
    canDelete: actionReady && (orgState === "closed" || orgState === "archived"),
    canResume: canRunResume && idle && orgState === "closed" && detailView.resources.nativeResume.canAttemptResume,
    pendingAction: detailView.pendingAction?.action,
  };
}

interface PagedSessionOptionRowProps {
  idPrefix: string;
  row: PagedSessionRowItem;
  index: number;
  totalCount: number;
  rowHeight: number;
  isFocused: boolean;
  onSelect: (id: string, createdAt: string) => void;
}

const PagedSessionOptionRow = memo(function PagedSessionOptionRow({
  idPrefix,
  row,
  index,
  totalCount,
  rowHeight,
  isFocused,
  onSelect,
}: Readonly<PagedSessionOptionRowProps>) {
  const pending = pendingBadgeText(row);
  const title = row.summary.title.trim() || row.summary.id;
  return (
    <li
      id={optionDomId(idPrefix, row.summary.id)}
      role="option"
      aria-selected={row.isSelected}
      aria-setsize={totalCount}
      aria-posinset={index + 1}
      data-session-id={row.summary.id}
      data-row-index={index}
      data-live={row.isLive ? "true" : "false"}
      data-focused={isFocused ? "true" : "false"}
      style={{ height: rowHeight, boxSizing: "border-box" }}
      onClick={() => onSelect(row.summary.id, row.summary.createdAt)}
    >
      <HarnessIcon tool={row.summary.harness} size={17} />
      <span data-testid="paged-row-title" title={title}>{title}</span>
      <span data-testid="paged-row-state">{row.isLive ? "live" : row.summary.state}</span>
      {row.summary.branch ? <span data-testid="paged-row-branch" title={row.summary.branch}>{row.summary.branch}</span> : null}
      {pending ? <span data-testid="paged-row-pending">{pending}</span> : null}
    </li>
  );
});

function ResourceItem({
  kind,
  status,
}: Readonly<{
  kind: "worktree" | "plan" | "replay" | "nativeResume";
  status: Pick<ResourceStatusView, "availability" | "label" | "reason">;
}>) {
  return (
    <li data-resource={kind} data-availability={status.availability}>
      <span>{status.label}</span>
      {status.reason ? <span>{status.reason}</span> : null}
    </li>
  );
}

interface PagedSessionsHeaderProps {
  totalLiveCount: number;
  isReconnecting: boolean;
  activeStateFilter: PagedHistoryStateFilter;
  searchText: string;
  searchInputRef?: RefObject<HTMLInputElement | null>;
  onQueryStateChange: (state: PagedHistoryStateFilter) => void;
  onSearchTextChange: (value: string) => void;
  onSearchSubmit: (value: string) => void;
}

function PagedSessionsHeader({
  totalLiveCount,
  isReconnecting,
  activeStateFilter,
  searchText,
  searchInputRef,
  onQueryStateChange,
  onSearchTextChange,
  onSearchSubmit,
}: Readonly<PagedSessionsHeaderProps>) {
  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    onSearchSubmit(searchText);
  };
  return (
    <header data-testid="paged-sessions-header">
      <span data-testid="paged-active-count">Active: {totalLiveCount}</span>
      {isReconnecting ? (
        <output data-testid="paged-reconnecting">Reconnecting to live updates…</output>
      ) : null}
      <div role="group" aria-label="Session state filter">
        {STATE_FILTERS.map(filter => (
          <button
            key={filter.value}
            type="button"
            data-filter={filter.value}
            aria-pressed={activeStateFilter === filter.value}
            onClick={() => onQueryStateChange(filter.value)}
          >
            {filter.label}
          </button>
        ))}
      </div>
      <form onSubmit={handleSubmit}>
        <input
          ref={searchInputRef}
          type="search"
          aria-label="Search sessions"
          data-testid="paged-search-input"
          value={searchText}
          onChange={event => onSearchTextChange(event.currentTarget.value)}
        />
        <button type="submit" data-testid="paged-search-submit">Search</button>
        {searchText ? (
          <button
            type="button"
            data-testid="paged-search-clear"
            onClick={() => {
              onSearchTextChange("");
              onSearchSubmit("");
            }}
          >
            Clear
          </button>
        ) : null}
      </form>
    </header>
  );
}

interface PagedSessionsAlertsProps {
  historyNotice: PagedSessionsListView["historyNotice"];
  canRetryHistory: boolean;
  mutationError: PagedMutationError | null;
  onRetryHistory: () => void;
  onDismissMutationError: () => void;
}

function PagedSessionsAlerts({
  historyNotice,
  canRetryHistory,
  mutationError,
  onRetryHistory,
  onDismissMutationError,
}: Readonly<PagedSessionsAlertsProps>) {
  return (
    <>
      {historyNotice ? (
        <div
          role="alert"
          data-testid="paged-history-notice"
          data-error-category={historyNotice.category}
        >
          <span>{historyNotice.message}</span>
          {canRetryHistory ? (
            <button type="button" data-testid="paged-retry-history" onClick={onRetryHistory}>
              Retry
            </button>
          ) : null}
        </div>
      ) : null}

      {mutationError ? (
        <div
          role="alert"
          data-testid="paged-mutation-error"
          data-error-category={mutationError.notice.category}
        >
          <span>
            {mutationError.operation}: {mutationError.notice.message}
          </span>
          <button type="button" data-testid="paged-dismiss-mutation-error" onClick={onDismissMutationError}>
            Dismiss
          </button>
        </div>
      ) : null}
    </>
  );
}

interface PagedDetailActionsProps {
  detailView: ReadyDetailView;
  canRunAction: boolean;
  canRunResume: boolean;
  onAction: (precondition: PagedSessionActionPrecondition, action: PagedSessionAction) => void;
  onResume: (id: string, createdAt: string) => void;
}

function PagedDetailActions({
  detailView,
  canRunAction,
  canRunResume,
  onAction,
  onResume,
}: Readonly<PagedDetailActionsProps>) {
  const precondition = preconditionFromDetailView(detailView)!;
  const { orgState, canArchive, canRestore, canDelete, canResume, pendingAction } = resolveDetailActionState(
    detailView,
    canRunAction,
    canRunResume,
  );

  return (
    <div data-testid="paged-detail-actions">
      {orgState === "archived" ? (
        <button
          type="button"
          data-testid="paged-action-restore"
          disabled={!canRestore}
          onClick={() => onAction(precondition, "restore")}
        >
          {pendingAction === "restore" ? "Restoring…" : "Restore"}
        </button>
      ) : (
        <button
          type="button"
          data-testid="paged-action-archive"
          disabled={!canArchive}
          onClick={() => onAction(precondition, "archive")}
        >
          {pendingAction === "archive" ? "Archiving…" : "Archive"}
        </button>
      )}
      <button
        type="button"
        data-testid="paged-action-delete"
        disabled={!canDelete}
        onClick={() => onAction(precondition, "delete")}
      >
        {pendingAction === "delete" ? "Deleting…" : "Delete"}
      </button>
      <button
        type="button"
        data-testid="paged-action-resume"
        disabled={!canResume}
        onClick={() => onResume(detailView.id, detailView.createdAt)}
      >
        {detailView.pendingResume ? "Resuming…" : "Resume"}
      </button>
    </div>
  );
}

interface PagedDetailReadyProps {
  detailView: ReadyDetailView;
  canRunAction: boolean;
  canRunResume: boolean;
  onAction: (precondition: PagedSessionActionPrecondition, action: PagedSessionAction) => void;
  onResume: (id: string, createdAt: string) => void;
}

function PagedDetailReady({
  detailView,
  canRunAction,
  canRunResume,
  onAction,
  onResume,
}: Readonly<PagedDetailReadyProps>) {
  return (
    <section
      aria-label="Session details"
      data-testid="paged-detail-ready"
      data-session-id={detailView.id}
      data-off-page={detailView.isOffPage ? "true" : "false"}
      data-org-state={detailView.organization.state}
    >
      <h3 data-testid="paged-detail-title">{detailView.title}</h3>
      {detailView.isOffPage ? (
        <p data-testid="paged-detail-off-page">Outside loaded history window — record retained</p>
      ) : null}

      <dl data-testid="paged-detail-recorded">
        <dt>Recorded branch</dt>
        <dd data-testid="paged-recorded-branch">{detailView.recorded.branch ?? "None"}</dd>
        <dt>Current branch</dt>
        <dd data-testid="paged-current-branch">{detailView.currentBranch ?? "Unavailable"}</dd>
        <dt>Repository</dt>
        <dd data-testid="paged-recorded-repo">{detailView.recorded.repository ?? "None"}</dd>
        <dt>Harness</dt>
        <dd data-testid="paged-recorded-harness">{detailView.recorded.harness}</dd>
        <dt>Summary</dt>
        <dd data-testid="paged-recorded-summary">{detailView.recorded.summary ?? "None"}</dd>
      </dl>

      {detailView.branchDrifted ? (
        <p data-testid="paged-branch-drifted">
          Checkout branch changed since this session ended; recorded branch is preserved.
        </p>
      ) : null}

      <ul data-testid="paged-detail-resources">
        <ResourceItem kind="worktree" status={detailView.resources.worktree} />
        <ResourceItem kind="plan" status={detailView.resources.plan} />
        <ResourceItem kind="replay" status={detailView.resources.replay} />
        <ResourceItem kind="nativeResume" status={detailView.resources.nativeResume} />
      </ul>

      <PagedDetailActions
        detailView={detailView}
        canRunAction={canRunAction}
        canRunResume={canRunResume}
        onAction={onAction}
        onResume={onResume}
      />
    </section>
  );
}

interface PagedSessionDetailPaneProps {
  detailView: PagedSelectedDetailView | null;
  canRunAction: boolean;
  canRunResume: boolean;
  onRetryDetail: () => void;
  onAction: (precondition: PagedSessionActionPrecondition, action: PagedSessionAction) => void;
  onResume: (id: string, createdAt: string) => void;
}

const PagedSessionDetailPane = memo(function PagedSessionDetailPane({
  detailView,
  canRunAction,
  canRunResume,
  onRetryDetail,
  onAction,
  onResume,
}: Readonly<PagedSessionDetailPaneProps>) {
  if (!detailView) {
    return (
      <section aria-label="Session details" data-testid="paged-detail-empty">
        <p>Select a session to inspect its recorded facts and current availability.</p>
      </section>
    );
  }
  if (detailView.status === "loading") {
    return (
      <section aria-label="Session details" data-testid="paged-detail-loading">
        <output>Loading session details…</output>
      </section>
    );
  }
  if (detailView.status === "not-found") {
    return (
      <section aria-label="Session details" data-testid="paged-detail-not-found">
        <p>Session record not found.</p>
      </section>
    );
  }
  if (detailView.status === "unavailable") {
    return (
      <section aria-label="Session details" data-testid="paged-detail-unavailable">
        <div role="alert">
          <p>{detailView.notice.message}</p>
          {detailView.canRetry ? (
            <button type="button" data-testid="paged-retry-detail" onClick={onRetryDetail}>
              Retry
            </button>
          ) : null}
        </div>
      </section>
    );
  }

  return (
    <PagedDetailReady
      detailView={detailView}
      canRunAction={canRunAction}
      canRunResume={canRunResume}
      onAction={onAction}
      onResume={onResume}
    />
  );
});

interface MenuAnchor {
  target: PagedSessionActionPrecondition;
  label: string;
  x: number;
  y: number;
  invoker: HTMLUListElement;
}

function PagedRowMenu({ anchor, controller, onDismiss, onAction }: {
  anchor: MenuAnchor;
  controller: PagedController;
  onDismiss: () => boolean;
  onAction: NonNullable<PagedSessionsViewProps["onMenuAction"]>;
}) {
  const [detail, setDetail] = useState<SessionDetail | null>();
  useEffect(() => {
    const request = new AbortController();
    controller.readMenuDetail(anchor.target, request).then(
      value => { if (!request.signal.aborted) setDetail(value); },
      () => { if (!request.signal.aborted) setDetail(null); },
    );
    return () => request.abort();
  }, [anchor, controller]);

  const actions = organizationActions(anchor.target.state, !!detail?.actions.favorited);
  const diagnostic = detail === undefined ? "Loading session actions..." : detail ? undefined : changedMessage;
  return <SessionActionMenu anchor={anchor} label={anchor.label} actions={actions}
    disabled={!detail} diagnostic={diagnostic} onDismiss={onDismiss}
    onAction={action => {
      onDismiss();
      if (detail && action !== "resume" && controller.isActionPreconditionCurrent(anchor.target)) {
        onAction(anchor.target, action, detail);
      }
    }} />;
}

export interface PagedSessionsViewProps {
  menuController?: PagedController;
  onMenuAction?: (target: PagedSessionActionPrecondition, action: PagedSessionAction, detail: SessionDetail) => void;
  listView: PagedSessionsListView;
  detailView: PagedSelectedDetailView | null;
  canRunAction: boolean;
  canRunResume: boolean;
  mutationError?: PagedMutationError | null;
  query: PagedHistoryQuery;
  searchText: string;
  scrollTop: number;
  viewportHeight: number;
  rowHeight: number;
  overscan: number;
  focusedSessionId: string | null;
  searchInputRef?: RefObject<HTMLInputElement | null>;
  scrollerRef?: RefObject<HTMLDivElement | null>;
  onQueryStateChange: (state: PagedHistoryStateFilter) => void;
  onSearchTextChange: (value: string) => void;
  onSearchSubmit: (value: string) => void;
  onScrollTopChange: (scrollTop: number) => void;
  onSelectSession: (id: string, createdAt: string) => void;
  onLoadOlder: () => void;
  onRetryHistory: () => void;
  onRetryDetail: () => void;
  onDismissMutationError: () => void;
  onAction: (precondition: PagedSessionActionPrecondition, action: PagedSessionAction) => void;
  onResume: (id: string, createdAt: string) => void;
  onListKeyDown: (event: KeyboardEvent<HTMLUListElement>) => void;
}

export function PagedSessionsView({
  menuController,
  onMenuAction,
  listView,
  detailView,
  canRunAction,
  canRunResume,
  mutationError = listView.mutationError,
  query,
  searchText,
  scrollTop,
  viewportHeight,
  rowHeight,
  overscan,
  focusedSessionId,
  searchInputRef,
  scrollerRef,
  onQueryStateChange,
  onSearchTextChange,
  onSearchSubmit,
  onScrollTopChange,
  onSelectSession,
  onLoadOlder,
  onRetryHistory,
  onRetryDetail,
  onDismissMutationError,
  onAction,
  onResume,
  onListKeyDown,
}: Readonly<PagedSessionsViewProps>) {
  const idPrefix = useId();
  const totalCount = listView.visibleRows.length;
  const effectiveRowHeight = sanitizeVirtualRowHeight(rowHeight);
  const effectiveViewportHeight = sanitizeVirtualViewportHeight(viewportHeight, effectiveRowHeight);
  const win = computeVirtualWindow({
    totalCount,
    scrollTop,
    viewportHeight: effectiveViewportHeight,
    rowHeight: effectiveRowHeight,
    overscan,
  });
  const renderedRows = listView.visibleRows.slice(win.startIndex, win.endIndex);
  const activeDescendant = focusedSessionId && renderedRows.some(row => row.summary.id === focusedSessionId)
    ? optionDomId(idPrefix, focusedSessionId)
    : undefined;

  const [menu, setMenu] = useState<MenuAnchor | null>(null);
  const dismissMenu = useCallback(() => {
    setMenu(null);
    menu?.invoker.focus({ preventScroll: true });
    return document.activeElement === menu?.invoker;
  }, [menu]);
  const menuRow = menu && renderedRows.find(row => actionPreconditionFromSummary(row.summary).token === menu.target.token);
  const menuCurrent = menu && menuController?.isActionPreconditionCurrent(menu.target)
    && menuRow && !menuRow.pendingAction && !menuRow.pendingResume;
  useEffect(() => {
    if (menu && !menuCurrent) dismissMenu();
  }, [menu, menuCurrent, dismissMenu]);

  function openMenu(row: PagedSessionRowItem, invoker: HTMLUListElement, x: number, y: number) {
    if (!menuController || row.pendingAction || row.pendingResume || row.summary.state === "unknown") return;
    const target = actionPreconditionFromSummary(row.summary);
    if (menuController.isActionPreconditionCurrent(target)) {
      setMenu({ target, label: row.summary.title.trim() || target.id, x, y, invoker });
    }
  }

  const handleScroll = (event: UIEvent<HTMLDivElement>) => {
    if (menu) dismissMenu();
    onScrollTopChange(event.currentTarget.scrollTop);
  };

  return (
    <div data-testid="paged-sessions-surface">
      <PagedSessionsHeader
        totalLiveCount={listView.activeSummary.totalLiveCount}
        isReconnecting={listView.isReconnecting}
        activeStateFilter={query.state}
        searchText={searchText}
        searchInputRef={searchInputRef}
        onQueryStateChange={onQueryStateChange}
        onSearchTextChange={onSearchTextChange}
        onSearchSubmit={onSearchSubmit}
      />

      <PagedSessionsAlerts
        historyNotice={listView.historyNotice}
        canRetryHistory={listView.canRetryHistory}
        mutationError={mutationError}
        onRetryHistory={onRetryHistory}
        onDismissMutationError={onDismissMutationError}
      />

      {listView.isLoading && totalCount === 0 ? (
        <output data-testid="paged-loading">Loading sessions…</output>
      ) : null}

      {listView.isEmpty ? (
        <p data-testid="paged-empty">No sessions match this filter.</p>
      ) : null}

      <div
        ref={scrollerRef}
        data-testid="paged-list-scroller"
        data-loaded-rows={totalCount}
        style={{ height: effectiveViewportHeight, overflowY: "auto" }}
        onScroll={handleScroll}
      >
        <ul
          role="listbox"
          aria-label="Sessions"
          aria-busy={listView.isLoading}
          aria-activedescendant={activeDescendant}
          tabIndex={0}
          aria-keyshortcuts="Shift+F10"
          onContextMenu={event => {
            const option = (event.target as Element).closest<HTMLElement>('[role="option"]');
            const row = renderedRows.find(item => item.summary.id === option?.dataset.sessionId);
            if (!row) return;
            event.preventDefault();
            openMenu(row, event.currentTarget, event.clientX, event.clientY);
          }}
          onKeyDown={event => {
            if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) {
              onListKeyDown(event);
              return;
            }
            event.preventDefault();
            const row = renderedRows.find(item => focusedSessionId ? item.summary.id === focusedSessionId : item.isSelected);
            if (!row) return;
            const rect = document.getElementById(optionDomId(idPrefix, row.summary.id))?.getBoundingClientRect();
            if (rect) openMenu(row, event.currentTarget, rect.left, rect.bottom);
          }}
          style={{
            margin: 0,
            padding: 0,
            paddingTop: win.topSpacerPx,
            paddingBottom: win.bottomSpacerPx,
            boxSizing: "border-box",
            listStyle: "none",
          }}
        >
          {renderedRows.map((row, offset) => (
            <PagedSessionOptionRow
              key={`${row.summary.id}:${row.summary.createdAt}`}
              idPrefix={idPrefix}
              row={row}
              index={win.startIndex + offset}
              totalCount={totalCount}
              rowHeight={effectiveRowHeight}
              isFocused={focusedSessionId === row.summary.id}
              onSelect={onSelectSession}
            />
          ))}
        </ul>
      </div>

      {menuCurrent && menu && menuController && onMenuAction && (
        <PagedRowMenu key={menu.target.token} anchor={menu} controller={menuController}
          onDismiss={dismissMenu} onAction={onMenuAction} />
      )}
      <footer data-testid="paged-sessions-footer">
        {listView.isPartial ? (
          <span data-testid="paged-partial-indicator">Showing partial history window</span>
        ) : null}
        {listView.canLoadOlder ? (
          <button
            type="button"
            data-testid="paged-load-older"
            disabled={listView.isLoading}
            onClick={onLoadOlder}
          >
            Load older
          </button>
        ) : null}
      </footer>

      <PagedSessionDetailPane
        detailView={detailView}
        canRunAction={canRunAction}
        canRunResume={canRunResume}
        onRetryDetail={onRetryDetail}
        onAction={onAction}
        onResume={onResume}
      />
    </div>
  );
}

export interface PagedSearchRequest {
  sequence: number;
  query: string;
}

export interface PagedSessionsSurfaceProps {
  binding: SessionReadBinding | null;
  initialQuery?: PagedHistoryQueryInput;
  searchRequest?: PagedSearchRequest | null;
  onSearchRequestHandled?: (sequence: number) => void;
  initialSelectedId?: string | null;
  rowHeight?: number;
  viewportHeight?: number;
  overscan?: number;
  executeAction?: (request: PagedSessionActionRequest) => Promise<unknown>;
  /** Asked before an action is sent. `false` drops it. */
  confirmAction?: (detail: Pick<ReadyDetailView, "title" | "organization" | "actions">, action: PagedSessionAction) => boolean;
  executeResume?: (request: PagedSessionResumeRequest) => Promise<unknown>;
  onTerminalDispose?: (id: string) => void;
  onSelectionChange?: (selection: PagedSelectedDetailView | null) => void;
  /** The user chose a row. */
  onOpenSession?: (id: string) => void;
}

function keyToDirection(key: string): "next" | "prev" | "first" | "last" | null {
  if (key === "ArrowDown") return "next";
  if (key === "ArrowUp") return "prev";
  if (key === "Home") return "first";
  if (key === "End") return "last";
  return null;
}

function stepVirtualListFocus(
  rows: readonly PagedSessionRowItem[],
  anchor: string | null,
  direction: "next" | "prev" | "first" | "last",
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
): { id: string; nextScrollTop: number } | null {
  const target = resolveKeyboardNavigationTarget(rows, anchor, direction);
  if (!target) return null;
  const index = rows.findIndex(row => row.summary.id === target.id && row.summary.createdAt === target.createdAt);
  const nextScrollTop = index === -1
    ? scrollTop
    : scrollOffsetForRowIndex({ index, totalCount: rows.length, scrollTop, viewportHeight, rowHeight });
  return { id: target.id, nextScrollTop };
}

interface ListKeyDownContext {
  rows: readonly PagedSessionRowItem[];
  focusedId: string | null;
  selectionId: string | null;
  scrollTop: number;
  viewportHeight: number;
  rowHeight: number;
  scroller: HTMLDivElement | null;
  onFocusChange: (id: string) => void;
  onScrollChange: (scrollTop: number) => void;
  onSelectSession: (id: string, createdAt: string) => void;
}

function dispatchListKeyDown(event: KeyboardEvent<HTMLUListElement>, ctx: ListKeyDownContext): void {
  if (ctx.rows.length === 0) return;
  const direction = keyToDirection(event.key);
  if (direction) {
    event.preventDefault();
    const step = stepVirtualListFocus(
      ctx.rows,
      ctx.focusedId ?? ctx.selectionId,
      direction,
      ctx.scrollTop,
      ctx.viewportHeight,
      ctx.rowHeight,
    );
    if (!step) return;
    ctx.onFocusChange(step.id);
    if (step.nextScrollTop !== ctx.scrollTop) {
      ctx.onScrollChange(step.nextScrollTop);
      if (ctx.scroller) ctx.scroller.scrollTop = step.nextScrollTop;
    }
    return;
  }
  if ((event.key === "Enter" || event.key === " ") && ctx.focusedId) {
    event.preventDefault();
    const focused = ctx.rows.find(row => row.summary.id === ctx.focusedId);
    if (focused) ctx.onSelectSession(focused.summary.id, focused.summary.createdAt);
  }
}

interface BindingCallbacks {
  executeAction?: (request: PagedSessionActionRequest) => Promise<unknown>;
  executeResume?: (request: PagedSessionResumeRequest) => Promise<unknown>;
  onTerminalDispose?: (id: string) => void;
}

function createSurfaceController(
  binding: SessionReadBinding,
  initialQuery: PagedHistoryQueryInput | undefined,
  callbacksRef: RefObject<BindingCallbacks>,
  onChange: (snapshot: PagedSessionsSnapshot) => void,
): PagedController | null {
  return createPagedSessionsController({
    binding,
    initialQuery,
    executeAction: request => {
      const handler = callbacksRef.current.executeAction;
      return handler ? handler(request) : Promise.reject(new Error("Session actions are not configured."));
    },
    executeResume: request => {
      const handler = callbacksRef.current.executeResume;
      return handler ? handler(request) : Promise.reject(new Error("Session resume is not configured."));
    },
    onTerminalDispose: id => callbacksRef.current.onTerminalDispose?.(id),
    onChange,
  });
}

function createBindingSnapshotHandler(
  bindingKey: string,
  queryRef: RefObject<PagedHistoryQuery>,
  latestSnapshotRef: RefObject<PagedSessionsSnapshot | null>,
  setSnapshotState: (next: { key: string; snapshot: PagedSessionsSnapshot }) => void,
  clearLocalError: () => void,
) {
  return (next: PagedSessionsSnapshot) => {
    const prevError = latestSnapshotRef.current?.lastMutationError ?? null;
    queryRef.current = next.query;
    latestSnapshotRef.current = next;
    if (next.lastMutationError !== null && next.lastMutationError !== prevError) {
      clearLocalError();
    }
    setSnapshotState({ key: bindingKey, snapshot: next });
  };
}

function runGuardedMutation(
  controllerRef: RefObject<PagedController | null>,
  latestSnapshotRef: RefObject<PagedSessionsSnapshot | null>,
  setLocalError: (error: PagedMutationError | null) => void,
  meta: { id: string; createdAt?: string; operation: PagedSessionAction | "resume" },
  invoke: (controller: PagedController) => Promise<unknown>,
): void {
  const controller = controllerRef.current;
  if (!controller) return;
  const priorError = latestSnapshotRef.current?.lastMutationError ?? null;
  setLocalError(null);
  const result = invoke(controller);
  // The controller publishes pending work synchronously and owns its errors.
  // By the time the action rejects, the user may already have dismissed the alert.
  const snapshot = latestSnapshotRef.current;
  const pending = meta.operation === "resume"
    ? snapshot?.pendingResumes[meta.id]
    : snapshot?.pendingActions[meta.id];
  void result.catch(error => {
    if (pending) return;
    if (controllerRef.current === controller && latestSnapshotRef.current?.lastMutationError === priorError) {
      setLocalError(preDispatchMutationError(meta.id, meta.createdAt, meta.operation, error));
    }
  });
}

function bindingKeyFor(binding: SessionReadBinding | null): string | null {
  const negotiated = binding ? negotiatedSessionReadBase(binding) : null;
  if (!negotiated || !binding) return null;
  return JSON.stringify([negotiated.origin, binding.workspaceIdentity, binding.sessionReadProtocol]);
}

function usePagedSessionsBinding(
  binding: SessionReadBinding | null,
  bindingKey: string | null,
  initialQuery: PagedHistoryQueryInput | undefined,
  initialSelectedId: string | null,
  callbacksRef: RefObject<BindingCallbacks>,
  onReset: (initialSearch: string) => void,
) {
  const bindingRef = useRef(binding);
  bindingRef.current = binding;
  const initialQueryRef = useRef(initialQuery);
  initialQueryRef.current = initialQuery;
  const initialSelectedIdRef = useRef(initialSelectedId);
  initialSelectedIdRef.current = initialSelectedId;
  const onResetRef = useRef(onReset);
  onResetRef.current = onReset;

  const controllerRef = useRef<PagedController | null>(null);
  const latestSnapshotRef = useRef<PagedSessionsSnapshot | null>(null);
  const queryRef = useRef<PagedHistoryQuery>({ ...initialQuery, state: initialQuery?.state ?? "all" });
  const [snapshotState, setSnapshotState] = useState<{ key: string; snapshot: PagedSessionsSnapshot } | null>(null);
  const [localErrorState, setLocalErrorState] = useState<{ key: string; error: PagedMutationError } | null>(null);

  useEffect(() => {
    const activeBinding = bindingRef.current;
    if (!bindingKey || !activeBinding) {
      controllerRef.current?.dispose();
      controllerRef.current = null;
      latestSnapshotRef.current = null;
      setSnapshotState(null);
      setLocalErrorState(null);
      return;
    }

    const startQuery = initialQueryRef.current;
    queryRef.current = { ...startQuery, state: startQuery?.state ?? "all" };
    latestSnapshotRef.current = null;
    setLocalErrorState(null);
    onResetRef.current(startQuery?.q ?? "");

    const onSnapshot = createBindingSnapshotHandler(
      bindingKey,
      queryRef,
      latestSnapshotRef,
      setSnapshotState,
      () => setLocalErrorState(null),
    );
    const controller = createSurfaceController(activeBinding, startQuery, callbacksRef, onSnapshot);
    controllerRef.current = controller;
    if (controller && initialSelectedIdRef.current) {
      void controller.selectSession({ id: initialSelectedIdRef.current });
    }

    return () => {
      controller?.dispose();
      if (controllerRef.current === controller) controllerRef.current = null;
      latestSnapshotRef.current = null;
    };
  }, [bindingKey, callbacksRef]);

  const snapshot = snapshotState?.key === bindingKey ? snapshotState.snapshot : null;
  const localError = localErrorState?.key === bindingKey ? localErrorState.error : null;
  const setLocalError = useCallback((error: PagedMutationError | null) => {
    setLocalErrorState(error && bindingKey ? { key: bindingKey, error } : null);
  }, [bindingKey]);

  return { controllerRef, latestSnapshotRef, queryRef, snapshot, localError, setLocalError };
}

function usePagedListNavigation(
  listView: PagedSessionsListView | null,
  selectionId: string | null,
  viewportHeight: number,
  rowHeight: number,
  onSelectSession: (id: string, createdAt: string) => void,
) {
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const scrollTopRef = useRef(0);
  const [focusedSessionId, setFocusedSessionId] = useState<string | null>(null);
  const focusedSessionIdRef = useRef<string | null>(null);

  const updateScrollTop = useCallback((next: number) => {
    scrollTopRef.current = next;
    setScrollTop(next);
  }, []);

  const updateFocusedSessionId = useCallback((next: string | null) => {
    focusedSessionIdRef.current = next;
    setFocusedSessionId(next);
  }, []);

  const resetPosition = useCallback(() => {
    updateScrollTop(0);
    updateFocusedSessionId(null);
    if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
  }, [updateScrollTop, updateFocusedSessionId]);

  const handleListKeyDown = useCallback((event: KeyboardEvent<HTMLUListElement>) => {
    dispatchListKeyDown(event, {
      rows: listView?.visibleRows ?? [],
      focusedId: focusedSessionIdRef.current,
      selectionId,
      scrollTop: scrollTopRef.current,
      viewportHeight,
      rowHeight,
      scroller: scrollerRef.current,
      onFocusChange: updateFocusedSessionId,
      onScrollChange: updateScrollTop,
      onSelectSession,
    });
  }, [listView, selectionId, viewportHeight, rowHeight, onSelectSession, updateFocusedSessionId, updateScrollTop]);

  return {
    scrollerRef,
    scrollTop,
    focusedSessionId,
    updateScrollTop,
    updateFocusedSessionId,
    resetPosition,
    handleListKeyDown,
  };
}

export function PagedSessionsSurface({
  binding,
  initialQuery,
  searchRequest = null,
  onSearchRequestHandled,
  initialSelectedId = null,
  rowHeight = DEFAULT_PAGED_ROW_HEIGHT,
  viewportHeight = DEFAULT_VIEWPORT_HEIGHT,
  overscan = DEFAULT_PAGED_OVERSCAN,
  executeAction,
  confirmAction,
  executeResume,
  onTerminalDispose,
  onSelectionChange,
  onOpenSession,
}: Readonly<PagedSessionsSurfaceProps>) {
  const bindingKey = bindingKeyFor(binding);
  const callbacksRef = useRef({ executeAction, confirmAction, executeResume, onTerminalDispose, onSelectionChange, onOpenSession });
  callbacksRef.current = { executeAction, confirmAction, executeResume, onTerminalDispose, onSelectionChange, onOpenSession };

  const [searchText, setSearchText] = useState(initialQuery?.q ?? "");
  const resetNavRef = useRef<() => void>(() => {});
  const resetUiState = useCallback((initialSearch: string) => {
    resetNavRef.current();
    setSearchText(initialSearch);
  }, []);

  const { controllerRef, latestSnapshotRef, queryRef, snapshot, localError, setLocalError } = usePagedSessionsBinding(
    binding,
    bindingKey,
    initialQuery,
    initialSelectedId,
    callbacksRef,
    resetUiState,
  );

  const listView = useMemo(() => (snapshot ? projectPagedSessionsList(snapshot) : null), [snapshot]);
  const detailView = useMemo(() => (snapshot ? projectSelectedSessionDetail(snapshot) : null), [snapshot]);
  const detailPrecondition = useMemo(() => preconditionFromDetailView(detailView), [detailView]);
  const detailReadyForMutation = Boolean(
    (snapshot?.source === "stream" || snapshot?.source === "rest")
    && detailPrecondition
    && controllerRef.current?.isActionPreconditionCurrent(detailPrecondition),
  );

  const selectSession = useCallback((id: string, createdAt: string) => {
    void controllerRef.current?.selectSession({ id, createdAt });
    callbacksRef.current.onOpenSession?.(id);
  }, [controllerRef]);

  const {
    scrollerRef,
    scrollTop,
    focusedSessionId,
    updateScrollTop,
    updateFocusedSessionId,
    resetPosition,
    handleListKeyDown,
  } = usePagedListNavigation(listView, snapshot?.selection?.id ?? null, viewportHeight, rowHeight, selectSession);
  resetNavRef.current = resetPosition;

  const handleSelectSession = useCallback((id: string, createdAt: string) => {
    updateFocusedSessionId(id);
    selectSession(id, createdAt);
  }, [updateFocusedSessionId, selectSession]);

  useEffect(() => {
    callbacksRef.current.onSelectionChange?.(detailView);
  }, [detailView]);

  const applyQuery = useCallback((nextQuery: PagedHistoryQuery) => {
    const controller = controllerRef.current;
    if (!controller) return;
    queryRef.current = nextQuery;
    resetPosition();
    void controller.setQuery(nextQuery);
  }, [controllerRef, queryRef, resetPosition]);

  const handleQueryStateChange = useCallback((state: PagedHistoryStateFilter) => {
    applyQuery({ ...queryRef.current, state });
  }, [applyQuery, queryRef]);

  const handleSearchSubmit = useCallback((value: string) => {
    const nextQuery: PagedHistoryQuery = { ...queryRef.current };
    if (value.length > 0) nextQuery.q = value;
    else delete nextQuery.q;
    applyQuery(nextQuery);
  }, [applyQuery, queryRef]);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const handledSearchSequenceRef = useRef<number | null>(null);
  const onSearchRequestHandledRef = useRef(onSearchRequestHandled);
  onSearchRequestHandledRef.current = onSearchRequestHandled;
  const hasView = Boolean(bindingKey && snapshot && listView);

  useEffect(() => {
    if (!searchRequest || !hasView || handledSearchSequenceRef.current === searchRequest.sequence) return;
    handledSearchSequenceRef.current = searchRequest.sequence;
    setSearchText(searchRequest.query);
    const desiredQuery = searchRequest.query.length > 0 ? searchRequest.query : undefined;
    if (queryRef.current.state !== "all" || queryRef.current.q !== desiredQuery) {
      applyQuery(desiredQuery ? { state: "all", q: desiredQuery } : { state: "all" });
    }
    searchInputRef.current?.focus();
    onSearchRequestHandledRef.current?.(searchRequest.sequence);
  }, [searchRequest, hasView, applyQuery, queryRef]);

  const handleLoadOlder = useCallback(() => {
    void controllerRef.current?.loadOlder();
  }, [controllerRef]);

  const handleRetryHistory = useCallback(() => {
    void controllerRef.current?.refreshHistory();
  }, [controllerRef]);

  const handleRetryDetail = useCallback(() => {
    const selection = latestSnapshotRef.current?.selection;
    if (!selection) return;
    void controllerRef.current?.selectSession({
      id: selection.id,
      ...(selection.createdAt !== undefined ? { createdAt: selection.createdAt } : {}),
    });
  }, [controllerRef, latestSnapshotRef]);

  const handleDismissMutationError = useCallback(() => {
    setLocalError(null);
    controllerRef.current?.clearMutationError();
  }, [controllerRef, setLocalError]);

  const handleAction = useCallback((precondition: PagedSessionActionPrecondition, action: PagedSessionAction, menuDetail?: SessionDetail) => {
    if (!callbacksRef.current.executeAction || latestSnapshotRef.current?.pendingActions[precondition.id]) return;
    const { confirmAction } = callbacksRef.current;
    const target = menuDetail ? {
      title: typeof menuDetail.document.label === "string" && menuDetail.document.label.trim() ? menuDetail.document.label : precondition.id,
      organization: menuDetail.organization,
      actions: menuDetail.actions,
    } : detailView?.status === "ready" ? detailView : null;
    if (!target || (confirmAction && !confirmAction(target, action))) return;
    runGuardedMutation(
      controllerRef,
      latestSnapshotRef,
      setLocalError,
      { id: precondition.id, createdAt: precondition.createdAt, operation: action },
      controller => controller.runSessionAction(precondition, action, menuDetail),
    );
  }, [controllerRef, latestSnapshotRef, setLocalError, detailView]);

  const handleResume = useCallback((id: string, createdAt: string) => {
    if (!callbacksRef.current.executeResume || latestSnapshotRef.current?.pendingResumes[id]) return;
    runGuardedMutation(
      controllerRef,
      latestSnapshotRef,
      setLocalError,
      { id, createdAt, operation: "resume" },
      controller => controller.runResumeSession({ id, createdAt }),
    );
  }, [controllerRef, latestSnapshotRef, setLocalError]);

  if (!bindingKey || !snapshot || !listView) return null;

  return (
    <PagedSessionsView
      menuController={executeAction ? controllerRef.current ?? undefined : undefined}
      onMenuAction={handleAction}
      listView={listView}
      detailView={detailView}
      canRunAction={detailReadyForMutation && Boolean(executeAction)}
      canRunResume={detailReadyForMutation && Boolean(executeResume)}
      mutationError={localError ?? listView.mutationError}
      query={snapshot.query}
      searchText={searchText}
      searchInputRef={searchInputRef}
      scrollTop={scrollTop}
      viewportHeight={viewportHeight}
      rowHeight={rowHeight}
      overscan={overscan}
      focusedSessionId={focusedSessionId}
      scrollerRef={scrollerRef}
      onQueryStateChange={handleQueryStateChange}
      onSearchTextChange={setSearchText}
      onSearchSubmit={handleSearchSubmit}
      onScrollTopChange={updateScrollTop}
      onSelectSession={handleSelectSession}
      onLoadOlder={handleLoadOlder}
      onRetryHistory={handleRetryHistory}
      onRetryDetail={handleRetryDetail}
      onDismissMutationError={handleDismissMutationError}
      onAction={handleAction}
      onResume={handleResume}
      onListKeyDown={handleListKeyDown}
    />
  );
}
