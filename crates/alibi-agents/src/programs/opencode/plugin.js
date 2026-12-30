// Alibi gives this to OpenCode for the sessions it opens, and only for them. It tells Alibi what
// happens, asks before a tool runs and brings back what the user answers there. If Alibi is gone,
// OpenCode goes on as if this was not here.

export const Alibi = async ({ client, directory }) => {
  // What the agent runs must not find it: another OpenCode would pass for this one.
  globalThis.alibiHook ??= process.env.ALIBI_HOOK;
  delete process.env.ALIBI_HOOK;
  const address = globalThis.alibiHook;
  if (!address) return {};

  const post = async (path, body, wait, signal) => {
    try {
      const stop = signal ?? AbortSignal.timeout(wait);
      const request = { method: "POST", body: JSON.stringify(body), signal: stop, timeout: false };
      return await (await fetch(address + path, request)).json();
    } catch {
      return null;
    }
  };

  let main = "";
  let model = "";
  const children = new Map(); // the id of a subagent and its kind
  const costs = new Map();
  const calls = new Map(); // when each began
  const refused = new Set();
  const failed = new Map(); // why a turn ended before its time
  const rooms = new Map(); // how much each model can remember
  const held = new Map(); // what waits for the user
  let returned = false;

  const say = (event, session, more, wait = 5000) => {
    const child = children.has(session)
      ? { agent_id: session, agent_type: children.get(session) }
      : {};
    const common = { hook_event_name: event, session_id: main, cwd: directory, model };
    return post("", { ...common, ...child, ...more }, wait);
  };

  const kind = (info) => info.agent || /@(\S+) subagent/.exec(info.title ?? "")?.[1] || "";
  const meet = async (info) => {
    if (info.parentID) {
      if (children.has(info.id)) return;
      children.set(info.id, kind(info));
      await say("SubagentStart", info.id, {});
    } else if (main !== info.id) {
      main = info.id;
      await say("SessionStart", main, {});
    }
  };
  // One that was there before: the user went back to it.
  const known = async (session) => {
    if (session === main || children.has(session)) return;
    const found = await client.session.get({ path: { id: session } }).catch(() => null);
    await meet(found?.data ?? { id: session });
  };

  const room = async (provider, id) => {
    const name = `${provider}/${id}`;
    if (!rooms.has(name)) {
      const all = await client.config.providers().catch(() => null);
      const own = all?.data?.providers?.find((p) => p.id === provider);
      rooms.set(name, own?.models?.[id]?.limit?.context ?? 0);
    }
    return rooms.get(name);
  };
  let told = "";
  let taken = null;
  const usage = async (info) => {
    const t = info.tokens ?? {};
    const used = (t.input ?? 0) + (t.output ?? 0) + (t.reasoning ?? 0)
      + (t.cache?.read ?? 0) + (t.cache?.write ?? 0);
    const all = await room(info.providerID, info.modelID);
    const cost = [...costs.values()].reduce((a, b) => a + b, 0);
    // An answer that was cut says nothing, and what was taken still is.
    if (used && all) taken = Math.min(100, (used / all) * 100);
    const now = {
      context_percent: taken,
      // A free model and one of a subscription cost the same: nothing that it can tell.
      cost_usd: cost || null,
    };
    if (JSON.stringify(now) === told) return;
    told = JSON.stringify(now);
    await say("AlibiUsage", main, { usage: now });
  };

  // What it said last.
  const last = async (session) => {
    const found = await client.session.messages({ path: { id: session } }).catch(() => null);
    const said = found?.data?.findLast((m) => m.info.role === "assistant");
    const parts = said?.parts.filter((p) => p.type === "text") ?? [];
    return parts.map((p) => p.text).join("\n");
  };

  const ended = async (session) => {
    if (failed.has(session)) {
      const why = failed.get(session);
      failed.delete(session);
      if (children.has(session)) return say("SubagentStop", session, { alibi_over: true });
      return why
        ? say("StopFailure", session, { error: why })
        : say("Notification", session, { notification_type: "idle_prompt" });
    }
    const child = children.has(session);
    // A subagent already gave its answer to its lead, so nobody can send it back.
    const said = { last_assistant_message: await last(session), alibi_over: child };
    const answer = await say(child ? "SubagentStop" : "Stop", session, said, 8000);
    if (answer?.decision === "block") {
      returned = true;
      await write(session, answer.reason);
    }
  };

  const write = async (session, text) => {
    const body = { parts: [{ type: "text", text }] };
    if (session) return client.session.promptAsync({ path: { id: session }, body });
    // Nothing was said yet, so there is no session to say it in. Not through its box, where the
    // user may be writing.
    const made = await client.session.create({ body: {} });
    const headers = { "Content-Type": "application/json" };
    const show = { url: "/tui/select-session", body: { sessionID: made.data.id }, headers };
    await client._client.post(show).catch(() => {});
    return client.session.promptAsync({ path: { id: made.data.id }, body });
  };

  // The user can answer in Alibi or in the terminal, whichever comes first.
  const hold = async (session, id, tool, input, reply) => {
    const gone = new AbortController();
    held.set(id, gone);
    const body = {
      hook_event_name: "PermissionRequest", session_id: main, cwd: directory, model,
      tool_name: tool, tool_input: input,
      ...(children.has(session) ? { agent_id: session, agent_type: children.get(session) } : {}),
    };
    const answer = await post("", body, 0, gone.signal);
    const decision = answer?.hookSpecificOutput?.decision;
    if (held.delete(id) && decision) await reply(decision).catch(() => {});
  };
  const settle = (id) => {
    held.get(id)?.abort();
    held.delete(id);
  };

  const permission = async (p) => {
    await known(p.sessionID);
    const input = { ...p.metadata };
    const patterns = p.patterns ?? [p.pattern ?? []].flat();
    if (!input.command && patterns.length) input.what = patterns.join("\n");
    await hold(p.sessionID, p.id, p.permission ?? p.type ?? "", input, async (decision) => {
      const yes = decision.behavior === "allow";
      // With a reason it goes on without that. Without one it stops.
      const body = { reply: yes ? "once" : "reject", message: yes ? undefined : decision.message };
      const headers = { "Content-Type": "application/json" };
      const said = await client._client.post({ url: `/permission/${p.id}/reply`, body, headers });
      if (!said.error) return;
      await client.postSessionIdPermissionsPermissionId({
        path: { id: p.sessionID, permissionID: p.id },
        body: { response: body.reply },
      });
    });
  };
  // Alibi joins the labels that were chosen with commas, which they may have too.
  const chosen = (one, answer) => {
    if (!one.multiple) return [answer];
    let rest = `, ${answer}, `;
    const labels = one.options.map((o) => o.label).sort((a, b) => b.length - a.length);
    return labels.filter((label) => {
      const there = rest.includes(`, ${label}, `);
      if (there) rest = rest.replace(`, ${label}, `, ", ");
      return there;
    });
  };
  const question = async (q) => {
    await known(q.sessionID);
    const questions = q.questions.map((one) => ({ ...one, multiSelect: one.multiple ?? false }));
    await hold(q.sessionID, q.id, "AskUserQuestion", { questions }, (decision) => {
      const own = `/question/${q.id}/`;
      if (decision.behavior !== "allow") return client._client.post({ url: own + "reject" });
      const answers = decision.updatedInput?.answers ?? {};
      const body = { answers: q.questions.map((one) => chosen(one, answers[one.question] ?? "")) };
      const headers = { "Content-Type": "application/json" };
      return client._client.post({ url: own + "reply", body, headers });
    });
  };

  const hear = {
    "session.created": ({ info }) => meet(info),
    "session.updated": async ({ info }) => {
      if (typeof info.cost === "number") costs.set(info.id, info.cost);
    },
    "message.updated": async ({ info }) => {
      if (info.role !== "assistant" || !info.time?.completed) return;
      const session = info.sessionID;
      if (session === main) await usage(info);
    },
    // A tool that fails never comes to `tool.execute.after`.
    "message.part.updated": async ({ part }) => {
      if (part.type !== "tool" || part.state.status !== "error") return;
      const began = calls.get(part.callID);
      if (refused.delete(part.callID) || began === undefined) return;
      calls.delete(part.callID);
      await say("PostToolUseFailure", part.sessionID, {
        tool_name: part.tool, tool_input: part.state.input, tool_use_id: part.callID,
        error: part.state.error, duration_ms: Date.now() - began,
      });
    },
    "session.error": async ({ sessionID, error }) => {
      if (!sessionID) return;
      const stopped = error?.name === "MessageAbortedError";
      failed.set(sessionID, stopped ? "" : error?.data?.message || error?.name || "It failed");
    },
    "session.idle": ({ sessionID }) => ended(sessionID),
    "permission.asked": permission,
    "permission.updated": permission,
    "permission.replied": async (p) => settle(p.requestID ?? p.permissionID),
    "question.asked": question,
    "question.replied": async (q) => settle(q.requestID),
    "question.rejected": async (q) => settle(q.requestID),
  };

  // Messages of the user written in Alibi, one after the other.
  let open = true;
  (async () => {
    while (open) {
      const began = Date.now();
      const news = await post("/told", {}, 40000);
      if (news?.text) await write(main, news.text).catch(() => {});
      else if (Date.now() - began < 1000) await new Promise((r) => setTimeout(r, 2000));
    }
  })();
  // It is ready before anybody writes to it.
  say("SessionStart", "", {});

  return {
    event: async ({ event }) => {
      const what = hear[event.type]?.(event.properties);
      // Waiting for the user must not hold everything else.
      if (!/^(permission|question)\./.test(event.type)) await what;
    },
    "chat.message": async ({ sessionID, model: chosen }, { parts }) => {
      await known(sessionID);
      if (chosen) model = `${chosen.providerID}/${chosen.modelID}`;
      if (children.has(sessionID)) return;
      // What Alibi sends back goes on with the same work.
      if (returned) return void (returned = false);
      const prompt = parts.filter((p) => p.type === "text" && !p.synthetic).map((p) => p.text);
      await say("UserPromptSubmit", sessionID, { prompt: prompt.join("\n") });
    },
    "tool.execute.before": async ({ tool, sessionID, callID }, { args }) => {
      await known(sessionID);
      calls.set(callID, Date.now());
      const body = { tool_name: tool, tool_input: args, tool_use_id: callID };
      if (args?.workdir) body.cwd = args.workdir;
      const answer = await say("PreToolUse", sessionID, body, 8000);
      const own = answer?.hookSpecificOutput;
      if (own?.permissionDecision !== "deny") return;
      refused.add(callID);
      throw new Error(own.permissionDecisionReason);
    },
    "tool.execute.after": async ({ tool, sessionID, callID, args }, out) => {
      const began = calls.get(callID) ?? Date.now();
      calls.delete(callID);
      const body = {
        tool_name: tool, tool_input: args, tool_use_id: callID, duration_ms: Date.now() - began,
        tool_response: { output: out?.output, metadata: out?.metadata },
      };
      if (args?.workdir) body.cwd = args.workdir;
      await say("PostToolUse", sessionID, body);
    },
    dispose: async () => {
      open = false;
    },
  };
};
