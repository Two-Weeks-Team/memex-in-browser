const form = document.getElementById("browser-action");
const kind = document.getElementById("browser-action-kind");
const address = document.getElementById("browser-action-url");
const quote = document.getElementById("browser-action-quote");
const approval = document.getElementById("browser-action-preview");
const summary = document.getElementById("browser-action-preview-text");
const status = document.getElementById("browser-action-result");
const previewButton = form.querySelector("button");
let ticket;
const errors = {
  source_closed: "미리 보기에서 선택한 원문 탭이 닫혔어요.",
  source_not_open: "원문 탭을 열어 주세요.",
  source_window_changed: "미리 보기에서 선택한 원문 탭이 다른 창으로 이동했어요.",
  source_changed: "현재 탭의 주소가 미리 보기와 달라요.",
  receiver_unavailable: "원문 탭에 연결할 수 없어요.",
  quote_not_found: "현재 탭에서 인용문을 찾을 수 없어요.",
};

kind.addEventListener("change", () => {
  quote.required = kind.value !== "open";
  document.getElementById("browser-action-quote-field").hidden = !quote.required;
});

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  previewButton.disabled = true;
  status.textContent = "";
  try {
    const { id: windowId } = await chrome.windows.getCurrent();
    const [tab] = await chrome.tabs.query({ active: true, windowId });
    const response = await chrome.runtime.sendMessage({
      type: "browser_action_preview",
      window_id: windowId,
      tab_id: tab?.id,
      action: { kind: kind.value, url: address.value, quote: quote.value },
    });
    if (!response?.ok) throw new Error("preview unavailable");
    const preview = response.preview;
    const title = Array.from(kind.options).find(option => option.value === preview.kind).text;
    summary.textContent = [title, preview.url, preview.quote].filter(Boolean).join("\n");
    ticket = response.ticket;
    form.hidden = true;
    approval.hidden = false;
    document.getElementById("browser-action-approve").focus();
  } catch (_) {
    status.textContent = "이 동작의 미리 보기를 만들 수 없어요.";
  } finally {
    previewButton.disabled = false;
  }
});

async function confirm(approved) {
  if (!ticket) return;
  const current = ticket;
  ticket = undefined;
  approval.hidden = true;
  try {
    const result = await chrome.runtime.sendMessage({
      type: "browser_action_confirm", ticket: current, approved,
    });
    status.dataset.result = result?.reason || "";
    status.textContent = approved
      ? (result?.ok ? "동작을 실행했어요." : errors[result?.reason] || "동작을 실행할 수 없어요.")
      : "동작을 취소했어요.";
  } catch (_) {
    status.textContent = "동작 요청이 연결되지 않았어요.";
  } finally {
    form.hidden = false;
    previewButton.focus();
  }
}

document.getElementById("browser-action-approve").addEventListener("click", () => confirm(true));
document.getElementById("browser-action-cancel").addEventListener("click", () => confirm(false));
