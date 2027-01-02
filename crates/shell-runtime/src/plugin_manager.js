// The Plugins panel: every plugin and built-in market provider under
// "Installed", the switched-on ones under "Active", each one's switch and why a
// folder was not read.
// Only this screen may send plugin.switch.

const LIST = "plugin.list";
const ROWS = "trade.lock.script.answers";

const listOf = (view) => (view.data[LIST] || {}).plugins || [];

// `words` in lines that fit `width`; a letter is about half a line high.
function wrap(words, width, unit) {
  const most = Math.max(12, Math.floor(width / (unit * 0.5)));
  const lines = [""];
  for (const word of words.split(" ")) {
    const last = lines[lines.length - 1];
    if (last && last.length + word.length >= most) lines.push(word);
    else lines[lines.length - 1] = last ? `${last} ${word}` : word;
  }
  return lines;
}

const PUT = "put its folder in the plugins folder of quantick's data folder and restart.";

function notes(plugin, rows, unread) {
  if (plugin.not_installed) {
    const state = unread ? "Not installed, or its folder could not be read" : "Not installed";
    return [[`${state}. To add it, ${PUT}`, "bad"]];
  }
  const out = [[plugin.description || "", "dim"]];
  if (plugin.doors.includes("program")) out.push(["A program. It is set in the config file.", "dim"]);
  else if (!plugin.doors.includes("scripts") && !plugin.doors.includes("feed")) out.push(["Built into quantick.", "dim"]);
  if (plugin.doors.includes("program") && plugin.on === false) out.push(["Off. Press its switch to turn it on.", "bad"]);
  if (typeof plugin.on === "boolean" && !plugin.doors.includes("scripts")) {
    out.push(["Its switch counts after a restart.", "dim"]);
  }
  const locks = rows.filter((r) => (r.counts || r.waits_until_next_session) && r.script.startsWith(`${plugin.id}/`)).length;
  if (plugin.on === false && locks) out.push([`${locks} ${locks === 1 ? "lock" : "locks"} still on`, "bad"]);
  return out.filter(([words]) => words);
}

screen({
  reads: [LIST, ROWS],

  drawer(view) {
    const { width, unit } = view;
    const listed = listOf(view);
    const all = listed.filter((p) => !p.not_installed);
    const absent = listed.filter((p) => p.not_installed);
    const unread = ((view.data[LIST] || {}).problems || []).length > 0;
    const active = all.filter((p) => p.on);
    const tab = (view.memo || {}).tab === "active" ? "active" : "installed";
    const rows = (view.data[ROWS] || {}).locks || [];
    const line = unit + 4;
    const shapes = [];
    let y = 0;
    const text = (x, words, ink, end = width) => {
      for (const part of wrap(words, end - x, unit)) {
        shapes.push(["text", x, y, end - x, part, ink]);
        y += line;
      }
    };
    const tabs = [["installed", `Installed ${all.length}`], ["active", `Active ${active.length}`]];
    tabs.forEach(([id, name], at) => {
      const x = (at * width) / 2;
      if (id === tab) shapes.push(["box", x, y, width / 2 - 4, line, "panel"]);
      shapes.push(["text", x + 6, y + 2, width / 2 - 12, name, id === tab ? "text" : "dim"]);
      shapes.push(["press", x, y, width / 2 - 4, line, `tab/${id}`, name]);
    });
    y += line + 8;
    for (const plugin of tab === "active" ? active : [...all, ...absent]) {
      if (typeof plugin.on === "boolean") {
        const word = plugin.on ? "off" : "on";
        shapes.push(["box", 0, y + 2, 30, unit, plugin.on ? "accent" : "panel"]);
        shapes.push(["box", plugin.on ? 16 : 2, y + 4, 12, unit - 4, "text"]);
        shapes.push(["press", 0, y, 32, line, `switch/${plugin.id}`, `Switch ${plugin.name} ${word}`]);
      }
      if (plugin.settings) {
        shapes.push(["text", width - 20, y + 2, 20, "\ue270", "dim"]);
        shapes.push(["press", width - 24, y, 24, line, `gear/${plugin.id}`, `Settings of ${plugin.name}`]);
      }
      text(40, `${plugin.name}  ${plugin.version}`, "text", plugin.settings ? width - 28 : width);
      for (const [words, ink] of notes(plugin, rows, unread)) text(40, words, ink);
      y += 8;
    }
    const read = view.data[LIST] || {};
    const problems = tab === "installed" ? read.problems || [] : [];
    for (const problem of read.error ? [read.error] : problems) text(0, problem, "bad");
    if (!all.some((p) => p.doors.includes("scripts") || p.doors.includes("program"))) {
      text(0, `To add one, ${PUT}`, "dim");
    }
    return { height: y, shapes };
  },

  press(id, value, view) {
    const at = id.indexOf("/");
    const [what, key] = [id.slice(0, at), id.slice(at + 1)];
    if (what === "tab") return { memo: { tab: key } };
    if (what === "gear") return { do: { call: "plugin.settings.form", input: { plugin: key } } };
    const plugin = listOf(view).find((p) => p.id === key);
    return { do: { call: "plugin.switch", input: { plugin: key, on: !plugin.on } } };
  },
});
