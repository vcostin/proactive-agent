import { Fragment, memo, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { type ChatState, chatItems, type LiveReply, type Outgoing } from '../../chat/reducer.ts';
import { clockTime, dayLabel, sameDay } from '../../lib/time.ts';
import type { ChatTurn } from '../../types.ts';
import { Icon } from '../common/Icon.tsx';
import { Markdown } from './Markdown.tsx';

interface Props {
  state: ChatState;
  onRetry: (key: string) => void;
  onEdit: (message: Outgoing) => void;
  empty: ReactNode;
}

export function MessageList({ state, onRetry, onEdit, empty }: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  const [showJump, setShowJump] = useState(false);

  const toBottom = () => {
    const el = scroller.current!;
    el.scrollTop = el.scrollHeight;
  };

  // Sending something always brings the view down.
  const sending = state.outbox.find(m => m.status === 'sending')?.key;
  const queuedCount = state.outbox.filter(m => m.status === 'queued').length;
  useLayoutEffect(() => {
    atBottom.current = true;
    setShowJump(false);
    toBottom();
  }, [sending, queuedCount]);

  // Otherwise follow new content only if the reader is already at the end.
  useLayoutEffect(() => {
    if (atBottom.current) toBottom();
  });
  useEffect(() => {
    const observer = new ResizeObserver(() => { if (atBottom.current) toBottom(); });
    observer.observe(scroller.current!);
    observer.observe(content.current!);
    return () => observer.disconnect();
  }, []);

  const onScroll = () => {
    const el = scroller.current!;
    atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    setShowJump(!atBottom.current);
  };

  const { settled, queued } = chatItems(state);
  const now = new Date();
  let previousDay: Date | null = null;

  const render = (items: typeof settled) => items.map(item => {
    const key = item.kind === 'turn' ? item.turn.id : item.message.key;
    const date = new Date(item.kind === 'turn' ? item.turn.created_at : item.message.createdAt);
    const newDay = !previousDay || !sameDay(previousDay, date);
    previousDay = date;
    return (
      <Fragment key={key}>
        {newDay && <div className="day">{dayLabel(date, now)}</div>}
        {item.kind === 'turn'
          ? <Turn turn={item.turn} />
          : <OutgoingMessage message={item.message} onRetry={onRetry} onEdit={onEdit} />}
      </Fragment>
    );
  });

  return (
    <div className="messages-wrap">
      <div className="messages" ref={scroller} onScroll={onScroll} tabIndex={0} aria-label="Conversation">
        <div className="messages-inner" ref={content} role="log" aria-busy={!!state.reply}>
          {settled.length === 0 && queued.length === 0 && !state.reply && empty}
          {render(settled)}
          {state.reply && <Reply reply={state.reply} />}
          {render(queued)}
        </div>
      </div>
      {showJump && (
        <button type="button" className="jump" onClick={() => { atBottom.current = true; setShowJump(false); toBottom(); }}>
          <Icon name="down" /> Latest
        </button>
      )}
    </div>
  );
}

const Turn = memo(function Turn({ turn }: { turn: ChatTurn }) {
  const date = new Date(turn.created_at);
  return (
    <article className={`message ${turn.role}`}>
      {turn.role === 'proactive'
        ? <div className="message-label"><Icon name="bell" /> Your assistant, on its own</div>
        : <span className="sr-only">{turn.role === 'user' ? 'You said:' : 'Assistant said:'}</span>}
      {turn.content
        ? <Markdown text={turn.content} />
        : <p className="muted">No reply.</p>}
      <div className="message-meta">
        {turn.stopped && <span>Stopped · </span>}
        <time dateTime={turn.created_at}>{clockTime(date)}</time>
      </div>
    </article>
  );
});

function OutgoingMessage({ message, onRetry, onEdit }: {
  message: Outgoing;
  onRetry: (key: string) => void;
  onEdit: (message: Outgoing) => void;
}) {
  const { status } = message;
  return (
    <article className={`message user ${status}`}>
      <span className="sr-only">You said:</span>
      <p className="plain">{message.text}</p>
      {status === 'failed' && (
        <p className="error-text" role="alert">Not answered: {message.error}</p>
      )}
      <div className="message-meta">
        {status === 'queued' && <span>Waiting to be sent · </span>}
        {message.source === 'voice' && <span>Spoken · </span>}
        <time dateTime={message.createdAt}>{clockTime(new Date(message.createdAt))}</time>
      </div>
      {status !== 'sending' && (
        <div className="message-actions">
          {status === 'failed' && (
            <button type="button" className="primary" onClick={() => onRetry(message.key)}>Try again</button>
          )}
          <button type="button" onClick={() => onEdit(message)}>Edit</button>
        </div>
      )}
    </article>
  );
}

const PHASES = {
  waiting_for_model: 'Waiting for the model to load…',
  thinking: 'Thinking…',
  writing: 'Writing…',
  idle: 'Writing…',
};

function Reply({ reply }: { reply: LiveReply }) {
  const thoughts = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (thoughts.current) thoughts.current.scrollTop = thoughts.current.scrollHeight;
  }, [reply.reasoning]);

  return (
    <article className="message assistant live">
      <div className="reply-state" role="status">
        <span className="pulse" aria-hidden="true" />
        {reply.stopping ? 'Stopping…' : PHASES[reply.phase]}
      </div>
      {reply.reasoning && (
        <details className="reasoning">
          <summary>Show reasoning</summary>
          <div className="reasoning-text" ref={thoughts}>{reply.reasoning}</div>
        </details>
      )}
      {reply.content && <Markdown text={reply.content} />}
    </article>
  );
}
