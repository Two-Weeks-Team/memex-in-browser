const KINDS = new Set(["open", "scroll", "highlight"]);
const LIFETIME = 30_000;

export function createBrowserActions({ panel, allowed, perform, now = Date.now }) {
  const pending = new Map();
  return {
    async prepare(input, source, target) {
      if (source !== panel || !KINDS.has(input?.kind) || typeof input.url !== "string" || input.url.length > 4096) {
        return { ok: false, reason: "unavailable" };
      }
      const action = { kind: input.kind, url: input.url };
      if (action.kind !== "open") {
        if (typeof input.quote !== "string" || !input.quote.trim() || input.quote.length > 300) {
          return { ok: false, reason: "invalid_quote" };
        }
        action.quote = input.quote;
      }
      if (!await allowed(action.url, action.quote)) return { ok: false, reason: "excluded" };
      for (const [ticket, item] of pending) {
        if (item.expires <= now()) pending.delete(ticket);
      }
      if (pending.size >= 20) return { ok: false, reason: "busy" };
      const ticket = crypto.randomUUID();
      pending.set(ticket, { action, target, expires: now() + LIFETIME });
      return { ok: true, ticket, preview: { ...action } };
    },

    async confirm(input, source) {
      if (source !== panel || typeof input?.ticket !== "string") return { ok: false, reason: "unavailable" };
      const item = pending.get(input.ticket);
      pending.delete(input.ticket);
      if (!item || item.expires <= now() || input.approved !== true) {
        return { ok: false, reason: "not_approved", kind: item?.action.kind };
      }
      const { kind } = item.action;
      if (!await allowed(item.action.url, item.action.quote)) return { ok: false, reason: "excluded", kind };
      const result = await perform(item.action, item.target);
      return result === true ? { ok: true, kind } : { ok: false, reason: result || "source_not_open", kind };
    },
  };
}
