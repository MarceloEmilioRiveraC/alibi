// The same as `plugin.js`, for OpenCode 2, which has another way of listening. Alibi gives it to
// the sessions it opens, and only to them. If Alibi is gone, OpenCode goes on as if this was not
// here.

// What is known is shared: OpenCode loads this once for each folder that a session works in.
const all = (globalThis.alibi ??= {
  address: process.env.ALIBI_HOOK,
  // The session, and maybe its model and what the user asks first.
  begin: JSON.parse(process.env.ALIBI_BEGIN ?? "{}"),
  main: "",
  begun: false, // whether the main session is there
  model: "",
  owner: null, // the only one that listens to what happens everywhere
  busy: false, // whether the main session works
  children: new Map(), // the id of a subagent and its kind
  sides: new Map(), // other sessions beside the main one, and whether they are only a question
  working: new Set(), // the subagents that have not ended
  costs: new Map(),
  calls: new Map(), // when each began, and with what
  refused: new Set(),
  rooms: new Map(), // how much each model can remember
  models: new Map(), // the one of each session
  held: new Map(), // what waits for the user
  words: new Map(), // what each session said last
  sent: new Set(), // what Alibi sent back, which is no new work
  told: "",
  taken: null,
});
// What the agent runs must not find it: another program would pass for this one.
delete process.env.ALIBI_HOOK;
delete process.env.ALIBI_BEGIN;
all.main ||= all.begin.session ?? "";

const post = async (path, body, wait, signal) => {
  try {
    const stop = signal ?? AbortSignal.timeout(wait);
    const request = { method: "POST", body: JSON.stringify(body), signal: stop, timeout: false };
    return await (await fetch(all.address + path, request)).json();
  } catch {
    return null;
  }
};

const who = (session) =>
  all.children.has(session) ? { agent_id: session, agent_type: all.children.get(session) } : {};

const listen = async (ctx) => {
  const me = {};
  const common = (event, session) => ({
    hook_event_name: event, session_id: all.main, cwd: ctx.location.directory, model: all.model,
    ...who(session),
  });
  const say = (event, session, more, wait = 5000) =>
    post("", { ...common(event, session), ...more }, wait);

  const meet = async (info) => {
    if (all.sides.has(info.parentID)) {
      all.sides.set(info.id, true);
    } else if (info.parentID) {
      if (all.children.has(info.id)) return;
      all.children.set(info.id, info.agent ?? "");
      all.working.add(info.id);
      await say("SubagentStart", info.id, {});
    } else if (all.main !== info.id && (all.busy || all.sides.get(info.id))) {
      // Something asked in between, or a session that the agent made. The work is still the other.
      if (!all.sides.has(info.id)) all.sides.set(info.id, false);
    } else if (all.main !== info.id || !all.begun) {
      all.sides.delete(info.id);
      const other = all.main !== info.id;
      all.main = info.id;
      all.begun = true;
      if (other) await say("SessionStart", info.id, {});
    }
  };
  const known = async (session) => {
    if ((session === all.main && all.begun) || all.children.has(session)) return;
    if (all.sides.has(session) && (all.busy || all.sides.get(session))) return;
    const found = await ctx.session.get({ sessionID: session }).catch(() => null);
    await meet(found ?? { id: session });
  };

  const room = async (model) => {
    const name = `${model.providerID}/${model.id}`;
    if (!all.rooms.has(name)) {
      const found = await ctx.model.list().catch(() => null);
      const own = found?.data?.find((m) => m.providerID === model.providerID && m.id === model.id);
      all.rooms.set(name, own?.limit?.context ?? 0);
    }
    return all.rooms.get(name);
  };
  const usage = async () => {
    const cost = [...all.costs.values()].reduce((a, b) => a + b, 0);
    // A free model and one of a subscription cost the same: nothing that it can tell.
    const now = { context_percent: all.taken, cost_usd: cost || null };
    if (JSON.stringify(now) === all.told) return;
    all.told = JSON.stringify(now);
    await say("AlibiUsage", all.main, { usage: now });
  };

  // Its window asks before the models are there, and then another one answers. Here they are.
  const write = async (text) => {
    const sessionID = all.main;
    if (!all.begun) {
      const there = await ctx.session.get({ sessionID }).catch(() => null);
      if (!there) await ctx.session.create({ id: sessionID });
    }
    await ctx.session.prompt({ sessionID, text });
  };
  const begin = async () => {
    const { session: sessionID, model, prompt } = all.begin;
    all.begin = {};
    if (sessionID && model) {
      const [providerID, ...rest] = model.split("/");
      const chosen = { providerID, id: rest.join("/") };
      // One that goes on has its own, and a new one is not there yet.
      await ctx.session.switchModel({ sessionID, model: chosen })
        .catch(() => ctx.session.create({ id: sessionID, model: chosen }))
        .catch(() => {});
    }
    if (sessionID && prompt) await write(prompt);
  };
  const send = async (session, text) => {
    all.sent.add(text);
    await ctx.session.prompt({ sessionID: session, text });
  };
  const ended = async (session, event, more) => {
    await known(session);
    if (all.sides.has(session)) return;
    const child = all.children.has(session);
    if (session === all.main) all.busy = false;
    if (child) all.working.delete(session);
    const name = child ? "SubagentStop" : event;
    const tasks = [...all.working].map((id) => ({ id, type: "subagent", status: "running" }));
    // A subagent already gave its answer to its lead, so nobody can send it back.
    const said = {
      last_assistant_message: all.words.get(session) ?? "", background_tasks: tasks,
      alibi_over: child,
    };
    const answer = await say(name, session, { ...said, ...more }, 8000);
    if (answer?.decision === "block") await send(session, answer.reason);
  };

  // The user can answer in Alibi or in the terminal, whichever comes first.
  const hold = async (session, id, tool, input, reply) => {
    await known(session);
    // It is asked in its own terminal, where the user opened it.
    if (all.sides.has(session)) return;
    const gone = new AbortController();
    all.held.set(id, gone);
    const body = { ...common("PermissionRequest", session), tool_name: tool, tool_input: input };
    const answer = await post("", body, 0, gone.signal);
    const decision = answer?.hookSpecificOutput?.decision;
    if (all.held.delete(id) && decision) await reply(decision).catch(() => {});
  };
  const settle = (id) => {
    all.held.get(id)?.abort();
    all.held.delete(id);
  };
  const call = (at) => (at ? `${at.messageID}/${at.id}` : "");

  const permission = (p) => {
    const about = all.calls.get(call(p.source));
    const input = { ...(about?.input ?? p.metadata) };
    if (!about && p.resources.length) input.what = p.resources.join("\n");
    return hold(p.sessionID, p.id, about?.tool ?? p.action, input, (decision) => {
      const yes = decision.behavior === "allow";
      // With a reason it goes on without that. Without one it stops.
      const message = yes ? undefined : decision.message || undefined;
      const asked = { sessionID: p.sessionID, requestID: p.id };
      return ctx.permission.reply({ ...asked, decision: yes ? "once" : "reject", message });
    });
  };
  // Alibi joins the labels that were chosen with commas, which they may have too.
  const chosen = (field, answer) => {
    if (field.type !== "multiselect") return answer;
    let rest = `, ${answer}, `;
    const labels = field.options.map((o) => o.label).sort((a, b) => b.length - a.length);
    const known = labels.filter((label) => {
      const there = rest.includes(`, ${label}, `);
      if (there) rest = rest.replace(`, ${label}, `, ", ");
      return there;
    });
    return known.length || !answer ? known : [answer];
  };
  const question = ({ form }) => {
    // Others are for the terminal: a sign-in, or something that a server of tools asks.
    if (form.metadata?.kind !== "question") return;
    const questions = form.fields.map((f) => ({
      question: f.description ?? f.title ?? "", header: f.title ?? "", options: f.options ?? [],
      multiSelect: f.type === "multiselect",
    }));
    const about = { sessionID: form.sessionID, formID: form.id };
    return hold(form.sessionID, form.id, "AskUserQuestion", { questions }, (decision) => {
      if (decision.behavior !== "allow") return ctx.session.form.cancel(about);
      const answers = decision.updatedInput?.answers ?? {};
      const said = form.fields.map((f, n) => [f.key, answers[questions[n].question]]);
      const given = said.filter(([, answer]) => answer !== undefined);
      const fields = Object.fromEntries(form.fields.map((f) => [f.key, f]));
      const answer = Object.fromEntries(given.map(([key, a]) => [key, chosen(fields[key], a)]));
      return ctx.session.form.reply({ ...about, answer });
    });
  };

  const hear = {
    "session.created": (s) => meet({ ...s, id: s.sessionID }),
    "session.forked": async ({ sessionID }, about) => {
      if (about?.sideThread) all.sides.set(sessionID, true);
    },
    "session.step.started": async ({ sessionID, model }) => {
      all.models.set(sessionID, model);
      if (sessionID === all.main) all.model = `${model.providerID}/${model.id}`;
    },
    "session.step.ended": async ({ sessionID, tokens: t }) => {
      const model = all.models.get(sessionID);
      if (sessionID !== all.main || !model) return;
      const used = t.input + t.output + t.reasoning + t.cache.read + t.cache.write;
      const space = await room(model);
      if (used && space) all.taken = Math.min(100, (used / space) * 100);
      await usage();
    },
    "session.usage.updated": async ({ sessionID, cost }) => {
      all.costs.set(sessionID, cost);
      await usage();
    },
    "session.text.ended": async (s) => void all.words.set(s.sessionID, s.text),
    "session.execution.started": async ({ sessionID }) => {
      if (all.children.has(sessionID)) all.working.add(sessionID);
      if (sessionID === all.main) all.busy = true;
      all.words.delete(sessionID);
    },
    "session.execution.succeeded": ({ sessionID }) => ended(sessionID, "Stop", {}),
    "session.execution.failed": ({ sessionID, error }) =>
      ended(sessionID, "StopFailure", { error: error?.message || error?.type || "It failed" }),
    "session.execution.interrupted": async ({ sessionID, reason }) => {
      // Another turn took its place, so it goes on.
      if (reason === "superseded") return;
      await ended(sessionID, "Notification", { notification_type: "idle_prompt" });
    },
    "permission.asked": permission,
    "permission.replied": async (p) => settle(p.requestID),
    "form.created": question,
    "form.replied": async (f) => settle(f.id),
    "form.cancelled": async (f) => settle(f.id),
  };

  const stop = new AbortController();
  (async () => {
    for await (const event of ctx.event.subscribe({ signal: stop.signal })) {
      all.owner ??= me;
      if (all.owner !== me) continue;
      const what = hear[event.type]?.(event.data, event.metadata)?.catch?.(() => {});
      // Waiting for the user must not hold everything else.
      if (!/^(permission|form)\./.test(event.type)) await what;
    }
  })().catch(() => {});

  // Messages of the user written in Alibi, one after the other.
  (async () => {
    while (!stop.signal.aborted) {
      if (all.owner && all.owner !== me) {
        await new Promise((r) => setTimeout(r, 2000));
        continue;
      }
      all.owner = me;
      const began = Date.now();
      const news = await post("/told", {}, 40000);
      if (news?.text) {
        await write(news.text).catch(() => {});
      } else if (Date.now() - began < 1000) await new Promise((r) => setTimeout(r, 2000));
    }
  })();

  await ctx.session.hook("prompt", async ({ sessionID, prompt }) => {
    await known(sessionID);
    if (all.sides.has(sessionID)) return;
    if (sessionID === all.main) all.busy = true;
    // What Alibi sends back goes on with the same work, and a subagent is told by its lead.
    if (all.sent.delete(prompt.text) || all.children.has(sessionID)) return;
    await say("UserPromptSubmit", sessionID, { prompt: prompt.text });
  });
  await ctx.tool.hook("execute.before", async (event) => {
    await known(event.sessionID);
    const id = call(event);
    all.calls.set(id, { began: Date.now(), tool: event.tool, input: event.input });
    // The blocks are for all of them.
    const aside = all.sides.has(event.sessionID) || undefined;
    const body = {
      tool_name: event.tool, tool_input: event.input, tool_use_id: id, alibi_aside: aside,
    };
    if (event.input?.workdir) body.cwd = event.input.workdir;
    const answer = await say("PreToolUse", event.sessionID, body, 8000);
    const own = answer?.hookSpecificOutput;
    if (own?.permissionDecision !== "deny") return;
    all.refused.add(id);
    throw new Error(own.permissionDecisionReason);
  });
  await ctx.tool.hook("execute.after", async (event) => {
    const id = call(event);
    const began = all.calls.get(id)?.began ?? Date.now();
    all.calls.delete(id);
    if (all.refused.delete(id) || all.sides.has(event.sessionID)) return;
    const body = {
      tool_name: event.tool, tool_input: event.input, tool_use_id: id,
      duration_ms: Date.now() - began,
    };
    if (event.input?.workdir) body.cwd = event.input.workdir;
    if (event.status === "error") {
      const error = event.error?.message ?? "It failed";
      return void (await say("PostToolUseFailure", event.sessionID, { ...body, error }));
    }
    const { content, metadata } = event.result ?? {};
    const texts = Array.isArray(content) ? content.filter((c) => c.type === "text") : [];
    const output = typeof content === "string" ? content : texts.map((c) => c.text).join("\n");
    await say("PostToolUse", event.sessionID, { ...body, tool_response: { output, metadata } });
  });
  // It is ready before anybody writes to it.
  say("SessionStart", "", {}).then(begin).catch(() => {});

  return () => {
    stop.abort();
    if (all.owner === me) all.owner = null;
  };
};

export default { id: "alibi", setup: (ctx) => (all.address ? listen(ctx) : undefined) };
