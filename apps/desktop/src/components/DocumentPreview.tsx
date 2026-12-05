import { useLayoutEffect, useRef, type ComponentProps } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import GithubSlugger from "github-slugger";
import type { PreviewState } from "../shellNavigation";
import { normalizeMarkdownLinkDestinations } from "../markdownLinks";
import { classifyPreviewLink } from "../documentPreviewLinks";

export interface PreviewReadingPosition {
  key: string;
  artifactId: string;
  top: number;
}

interface Props {
  preview: PreviewState;
  position: React.RefObject<PreviewReadingPosition | null>;
  onRefresh: () => void;
  onOpenReview: () => void;
}

function PreviewLink({ href, children, onAnchor }: ComponentProps<"a"> & { onAnchor: (href: string) => void }) {
  const link = classifyPreviewLink(href);
  if (link.kind === "anchor") return <a href={link.href} onClick={event => {
    event.preventDefault();
    onAnchor(link.href);
  }}>{children}</a>;
  if (link.kind === "external") return <a href={link.href} onClick={event => {
    event.preventDefault();
    void window.orkworks.openExternalLink(link.href);
  }}>{children}</a>;
  return <span className="document-preview-inert-link" title="This link cannot open in the preview">{children}</span>;
}

function previewStatus(preview: PreviewState): { role?: "alert" | "status"; text: string } | null {
  if (preview.disconnected) return { role: "alert", text: "The backend is disconnected. The document will reload when it reconnects." };
  if (preview.loading) return { role: "status", text: "Loading document…" };
  if (preview.error === "unavailable") return { role: "alert", text: "This document is unavailable. Refresh to try again." };
  if (preview.error === "unexpected") return { role: "alert", text: "The document could not be loaded. Refresh to try again." };
  return preview.document ? null : { text: "No document selected." };
}

export default function DocumentPreview({ preview, position, onRefresh, onOpenReview }: Props) {
  const contentRef = useRef<HTMLDivElement>(null);
  const target = preview.target;
  const document = preview.document;
  const status = previewStatus(preview);
  const key = target ? `${target.generation}:${target.sessionId}:${target.branch ?? ""}:${target.kind}:${target.selectionId}` : "";

  useLayoutEffect(() => {
    const scroller = contentRef.current;
    if (!scroller || !document) return;
    const slugger = new GithubSlugger();
    scroller.querySelectorAll<HTMLElement>("h1,h2,h3,h4,h5,h6").forEach(heading => {
      const slug = slugger.slug((heading.textContent ?? "").trim());
      if (!slug) return;
      heading.dataset.previewAnchor = slug;
    });
    const saved = position.current;
    scroller.scrollTop = saved?.key === key && saved.artifactId === document.artifactId
      ? Math.min(saved.top, Math.max(0, scroller.scrollHeight - scroller.clientHeight)) : 0;
  }, [document?.artifactId, key, position]);

  const openAnchor = (href: string) => {
    const scroller = contentRef.current;
    if (!scroller || !document) return;
    let id: string;
    try { id = decodeURIComponent(href.slice(1)); }
    catch { return; }
    const heading = [...scroller.querySelectorAll<HTMLElement>("[data-preview-anchor]")]
      .find(element => element.dataset.previewAnchor === id);
    if (!heading) return;
    scroller.scrollTop = Math.min(
      scroller.scrollTop + heading.getBoundingClientRect().top - scroller.getBoundingClientRect().top,
      Math.max(0, scroller.scrollHeight - scroller.clientHeight),
    );
    position.current = { key, artifactId: document.artifactId, top: scroller.scrollTop };
  };
  const components: Components = {
    a: props => <PreviewLink {...props} onAnchor={openAnchor} />,
    img: ({ alt }) => <span className="document-preview-inert-link">{alt || "Image omitted"}</span>,
  };

  return <div className="document-preview" data-document-preview>
    <div className="document-preview-actions">
      <button type="button" data-document-refresh disabled={!target || preview.loading || preview.disconnected} onClick={onRefresh}>Refresh</button>
      <button type="button" data-document-open-review disabled={!document || preview.loading} onClick={onOpenReview}>Open in Review</button>
    </div>
    {status ? <p role={status.role} className="document-preview-status">{status.text}</p>
      : document && <>
        <p className="document-preview-note">Relative links and images cannot open in this preview.</p>
        <div ref={contentRef} className="review-plan-content document-preview-content" data-document-preview-content
          tabIndex={0} role="region" aria-label="Document preview"
          onScroll={event => { position.current = { key, artifactId: document.artifactId, top: event.currentTarget.scrollTop }; }}>
          {document.content.trim() ? <ReactMarkdown remarkPlugins={[remarkGfm]} components={components} skipHtml>
            {normalizeMarkdownLinkDestinations(document.content)}
          </ReactMarkdown> : <p>This document is empty.</p>}
        </div>
      </>}
  </div>;
}
