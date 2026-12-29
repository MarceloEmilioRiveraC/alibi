// The part of `two.js` that runs in the window of OpenCode 2. It starts on its front page, and the
// session of Alibi begins without it: this takes the user there once it is worked in.

const { session } = JSON.parse(process.env.ALIBI_BEGIN ?? "{}");

const setup = (ctx) => {
  if (!session) return;
  let leave = [];
  const stop = () => leave.splice(0).forEach((one) => one());
  const go = (sessionID) => {
    if (sessionID !== session) return;
    stop();
    // Wherever else it is, the user went there.
    if (ctx.ui.router.current().type !== "home") return;
    ctx.ui.router.navigate({ type: "session", sessionID });
  };
  leave = ["session.execution.started", "session.created"].map((type) =>
    ctx.data.on(type, (event) => go(event.data.sessionID)));
  // It may have begun before anybody listened here.
  ctx.client.session.get({ sessionID: session }).then((found) => found && go(session), () => {});
  return stop;
};

export default { id: "alibi", setup };
