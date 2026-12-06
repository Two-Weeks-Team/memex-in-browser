import { bubbleModel } from "../lib/bubble.js";

const get = (id) => document.getElementById(id);
const refresh = get("dashboard-refresh");
const status = get("dashboard-status");
const wikiStatus = get("wiki-status");
const exportButton = get("wiki-export");

const topicNames = {
  technology: "기술",
  music: "음악",
  food: "음식",
  sports: "스포츠",
  travel: "여행",
  news: "뉴스",
  other: "기타",
};

const wikiErrors = {
  wiki_unavailable: "이 Mac의 위키 모델을 열 수 없어요. 설치 상태를 확인해 주세요.",
  wiki_busy: "다른 위키를 만드는 중이에요.",
  wiki_no_sources: "이 주제에 위키를 만들 수 있는 원문이 없어요.",
  wiki_no_selection: "원문에서 위키에 넣을 문장을 확인하지 못했어요.",
};

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function sourceLink(source) {
  const [safe] = bubbleModel({ links: [source] }).links;
  if (!safe) return undefined;
  const link = element("a", safe.title);
  link.href = safe.url;
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  link.dataset.pageId = source.page_id;
  return link;
}

async function buildWiki(topic, button) {
  button.disabled = true;
  wikiStatus.textContent = "이 Mac에서 위키를 만드는 중이에요.";
  try {
    const reply = await chrome.runtime.sendMessage({ type: "build_wiki", topic });
    if (reply?.type !== "wiki_built") {
      wikiStatus.textContent = wikiErrors[reply?.code] || "위키를 만들지 못했어요.";
      return;
    }
    await loadDashboard();
    wikiStatus.textContent = `원문에 연결된 문장 ${reply.sentences}개를 저장했어요.`;
  } catch (_) {
    wikiStatus.textContent = "위키를 만들지 못했어요.";
  } finally {
    button.disabled = false;
  }
}

function renderReading(reading, wikiAvailable, total) {
  const topics = get("reading-topics");
  topics.replaceChildren();
  if (!reading.topics.length) topics.append(element("p", "아직 읽기 기록이 없어요."));
  for (const topic of reading.topics) {
    const details = element("details");
    const dates = Object.entries(topic.visits_by_day).slice(-14);
    const history = element("ul");
    for (const [day, count] of dates) history.append(element("li", `${day} · ${count}회`));
    const sources = element("ul");
    for (const source of topic.sources) {
      const link = sourceLink(source);
      if (link) {
        const item = element("li");
        item.append(link);
        sources.append(item);
      }
    }
    details.append(element("summary", `${topic.title} · ${topic.readings}회`), history, sources);
    if (wikiAvailable) {
      const button = element("button", "이 주제로 위키 만들기");
      button.type = "button";
      button.addEventListener("click", () => buildWiki(topic.key, button));
      details.append(button);
    }
    topics.append(details);
  }

  const list = get("reading-profiles");
  const profiles = Object.values(reading.readings_by_profile).sort((left, right) => right.count - left.count);
  list.replaceChildren();
  for (const profile of profiles) {
    const percent = (profile.count / total).toLocaleString(undefined, { style: "percent", maximumFractionDigits: 1 });
    list.append(element("li", `${profile.name} · ${profile.count}회 · ${percent}`));
  }
}

function escapeMarkdown(text) {
  return text.replace(/[\\`*_{}\[\]<>()#+.!|~-]/g, "\\$&");
}

async function requestSourceAction(kind, url, quote) {
  try {
    const { id: windowId } = await chrome.windows.getCurrent();
    const [tab] = await chrome.tabs.query({ active: true, windowId });
    const proposed = await chrome.runtime.sendMessage({
      type: "browser_action_preview", window_id: windowId, tab_id: tab?.id, action: { kind, url, quote },
    });
    if (!proposed?.ok) {
      status.textContent = "이 원문은 조작할 수 없어요.";
      return;
    }
    const { preview } = proposed;
    const action = kind === "highlight" ? "이 문장을 강조할까요?" : "이 문장으로 스크롤할까요?";
    const approved = window.confirm(`${action}\n${preview.url}\n${preview.quote}`);
    const result = await chrome.runtime.sendMessage({ type: "browser_action_confirm", ticket: proposed.ticket, approved }).catch(() => null);
    status.textContent = !approved ? "취소했어요." : result?.ok
      ? "원문에서 문장을 찾았어요." : "원본을 연 뒤 같은 탭에서 다시 시도해 주세요.";
  } catch (_) {
    status.textContent = "이 원문은 조작할 수 없어요.";
  }
}

function renderWiki(wiki, topics) {
  const list = get("wiki-topics");
  const names = new Map(topics.map((topic) => [topic.key, topic.title]));
  const sections = new Map();
  const markdown = new Map();
  list.replaceChildren();
  for (const sentence of wiki) {
    const link = sourceLink(sentence.source);
    if (!link) continue;
    if (!sections.has(sentence.topic)) {
      const group = element("li");
      const title = names.get(sentence.topic) || sentence.source.title;
      const rows = element("ul");
      group.append(element("strong", title), rows);
      list.append(group);
      sections.set(sentence.topic, rows);
      markdown.set(sentence.topic, [`## ${escapeMarkdown(title)}`, ""]);
    }
    const row = element("li");
    row.dataset.pageId = sentence.source.page_id;
    row.append(`${sentence.text} `, link);
    for (const [kind, label] of [["scroll", "문장 위치"], ["highlight", "문장 강조"]]) {
      const button = element("button", label);
      button.type = "button";
      button.addEventListener("click", () => requestSourceAction(kind, link.href, sentence.text));
      row.append(button);
    }
    sections.get(sentence.topic).append(row);
    const url = link.href.replace(/[<>]/g, (character) => encodeURIComponent(character));
    markdown.get(sentence.topic).push(`- ${escapeMarkdown(sentence.text)} [출처](<${url}>)`);
  }
  exportButton.hidden = markdown.size === 0;
  exportButton.onclick = () => {
    const contents = [...markdown.values()].map((lines) => lines.join("\n")).join("\n\n");
    const url = URL.createObjectURL(new Blob([`# 읽기 위키\n\n${contents}\n`], { type: "text/markdown" }));
    const download = element("a");
    download.href = url;
    download.download = "memex-wiki.md";
    download.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
}

function renderYouTube(youtube) {
  const message = get("youtube-status");
  message.textContent = youtube.broken
    ? "YouTube 기록기가 화면의 추천 카드를 읽지 못했어요."
    : youtube.collecting ? "YouTube 기록을 수집 중이에요. 7일 뒤 비교표를 볼 수 있어요." : "";
  get("youtube-comparison").hidden = youtube.collecting;
  const rows = get("youtube-topics");
  rows.replaceChildren();
  for (const [topic, counts] of Object.entries(youtube.topics)) {
    const row = element("tr");
    const heading = element("th", topicNames[topic] || topic);
    heading.scope = "row";
    row.append(heading, ...["impression", "recommendation", "search"].map((source) => element("td", counts[source])));
    rows.append(row);
  }
}

async function loadDashboard() {
  refresh.disabled = true;
  status.textContent = "읽기 대시보드를 불러오는 중이에요.";
  try {
    const reply = await chrome.runtime.sendMessage({ type: "memory_dashboard" });
    if (reply?.type !== "memory_dashboard") throw new Error("dashboard unavailable");
    renderReading(reply.reading, reply.wiki_available, reply.total_readings);
    renderWiki(reply.wiki, reply.reading.topics);
    renderYouTube(reply.youtube);
    get("dashboard-views").hidden = false;
    status.textContent = reply.truncated ? "대시보드에 표시할 수 있는 항목을 불러왔어요." : "";
    refresh.textContent = "대시보드 새로고침";
  } catch (_) {
    status.textContent = "읽기 대시보드를 열지 못했어요.";
  } finally {
    refresh.disabled = false;
  }
}

const recording = get("youtube-recording");
const preferences = get("youtube-preferences");
chrome.storage.local.get("youtube_recording").then((saved) => {
  recording.checked = saved.youtube_recording === true;
}).catch(() => {});

recording.addEventListener("change", async () => {
  recording.disabled = true;
  const enabled = recording.checked;
  const reply = await chrome.runtime.sendMessage({ type: "set_youtube_recording", enabled }).catch(() => null);
  if (!reply?.ok) recording.checked = !enabled;
  preferences.textContent = reply?.ok
    ? enabled ? "다음에 여는 YouTube 페이지부터 기록해요." : "이 프로필의 새 기록 수집을 껐어요."
    : "기록 수집 설정을 저장하지 못했어요.";
  recording.disabled = false;
});

const clear = get("youtube-clear");
clear.addEventListener("click", async () => {
  if (!window.confirm("이 Chrome 프로필의 YouTube 기록을 지울까요?")) return;
  clear.disabled = true;
  const reply = await chrome.runtime.sendMessage({ type: "clear_youtube" }).catch(() => null);
  recording.checked = (await chrome.storage.local.get("youtube_recording").catch(() => ({}))).youtube_recording === true;
  preferences.textContent = reply?.type === "youtube_cleared"
    ? "이 프로필의 YouTube 기록을 지웠어요." : "기록을 지우지 못했어요.";
  if (reply?.type === "youtube_cleared") await loadDashboard();
  clear.disabled = false;
});

refresh.addEventListener("click", loadDashboard);
document.addEventListener("mib-memory-deleted", () => {
  if (!get("dashboard-views").hidden) void loadDashboard();
});
