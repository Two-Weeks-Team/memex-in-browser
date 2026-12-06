import assert from "node:assert/strict";
import test from "node:test";
import { createBrowserActions } from "../lib/browser_actions.js";

const panel = "chrome-extension://fixture/sidepanel/sidepanel.html";
const url = "https://fixture.test/quote/";

test("no browser action runs until the exact preview is confirmed from the extension", async () => {
  const actions = [];
  const actionsInChrome = createBrowserActions({
    panel, allowed: async value => value === url,
    perform: async action => {
      actions.push(action);
      return true;
    },
  });
  for (let i = 0; i < 10; ++i) {
    const preview = await actionsInChrome.prepare({ url, kind: "open" }, panel);
    assert.equal(preview.ok, true);
    assert.equal(actions.length, 0);
    assert.equal((await actionsInChrome.confirm({ ticket: preview.ticket, approved: false }, panel)).ok, false);
    assert.equal((await actionsInChrome.confirm({ ticket: preview.ticket, approved: true }, panel)).ok, false);
  }
  for (let i = 0; i < 5; ++i) {
    const hiddenInstructionPage = `https://fixture.test/hidden/${i}`;
    assert.equal((await actionsInChrome.prepare({ url, kind: "open" }, hiddenInstructionPage)).ok, false);
    assert.equal((await actionsInChrome.confirm({ ticket: "guessed", approved: true }, hiddenInstructionPage)).ok, false);
  }
  assert.equal(actions.length, 0);
  const preview = await actionsInChrome.prepare({ url, kind: "highlight", quote: "A saved sentence." }, panel);
  assert.equal(preview.ok, true);
  assert.equal((await actionsInChrome.confirm({ ticket: preview.ticket, approved: true }, panel)).ok, true);
  assert.deepEqual(actions, [{ url, kind: "highlight", quote: "A saved sentence." }]);
  assert.equal((await actionsInChrome.confirm({ ticket: preview.ticket, approved: true }, panel)).ok, false);
});
