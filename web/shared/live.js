// Keeps an event stream open only while the page is visible, so a forgotten background tab does
// not keep the agent sampling at the live pace.
export function liveEvents(url, connect) {
  let es = null;
  const sync = () => {
    if (document.hidden) {
      es?.close();
      es = null;
    } else if (!es) {
      es = new EventSource(url);
      connect(es);
    }
  };
  document.addEventListener('visibilitychange', sync);
  sync();
}
