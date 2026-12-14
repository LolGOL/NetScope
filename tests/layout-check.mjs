// Run separately from npm test against a locally built Windows release.
import assert from "node:assert/strict"
import { execFile, spawn } from "node:child_process"
import { mkdir, mkdtemp, writeFile } from "node:fs/promises"
import { createServer } from "node:net"
import { join, resolve } from "node:path"
import { parseArgs, promisify } from "node:util"
import { setTimeout as delay } from "node:timers/promises"

const { values } = parseArgs({
  options: {
    exe: { type: "string", default: "src-tauri/target/release/netscope.exe" },
    screenshots: { type: "string" },
    vpn: { type: "boolean" },
  },
})

const pages = [
  "Overview",
  "VPN",
  "Interfaces",
  "Routes",
  "Connections",
  "DNS",
  "Radar",
  "Incidents",
  "Experiments",
  "Settings",
]
const sizes = [
  [520, 440],
  [600, 900],
  [800, 600],
  [900, 650],
  [1024, 768],
  [1280, 800],
  [1920, 1080],
]
const run = promisify(execFile)

async function localPort() {
  const server = createServer()
  await new Promise((ready, fail) => {
    server.once("error", fail).listen(0, "127.0.0.1", ready)
  })
  const { port } = server.address()
  await new Promise((ready) => server.close(ready))
  return port
}

async function retry(read, label) {
  for (let attempt = 0; attempt < 125; attempt++) {
    const result = await read()
    if (result) return result
    await delay(80)
  }
  throw new Error("Timed out: " + label)
}

async function connect(port) {
  const target = await retry(async () => {
    const response = await fetch(
      "http://127.0.0.1:" + port + "/json/list",
    ).catch(() => null)
    if (!response?.ok) return null
    return (await response.json()).find(({ url }) =>
      /^https?:\/\/tauri\.localhost\b|^tauri:/.test(url),
    )
  }, "embedded WebView2")
  const socket = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((ready, fail) => {
    socket.addEventListener("open", ready, { once: true })
    socket.addEventListener("error", fail, { once: true })
  })
  const requests = new Map()
  let next = 0
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data)
    const request = requests.get(message.id)
    if (!request) return
    requests.delete(message.id)
    clearTimeout(request.timer)
    if (message.error) request.reject(new Error(message.error.message))
    else request.done(message.result)
  })
  socket.addEventListener("close", () => {
    for (const { reject, timer } of requests.values()) {
      clearTimeout(timer)
      reject(new Error("WebView2 disconnected"))
    }
    requests.clear()
  })
  return {
    close: () => socket.close(),
    send(method, params = {}) {
      return new Promise((done, reject) => {
        const id = ++next
        const timer = setTimeout(() => {
          requests.delete(id)
          reject(new Error("Timed out: " + method))
        }, 10000)
        requests.set(id, { done, reject, timer })
        socket.send(JSON.stringify({ id, method, params }))
      })
    },
  }
}

// Runs inside the real release WebView. Return geometry only.
function inspectLayout() {
  const problems = []
  const width = document.documentElement.clientWidth
  const workspace = document.querySelector(".workspace")
  const sidebar = document.querySelector(".sidebar")
  if (document.documentElement.scrollWidth > width + 1)
    problems.push("document scrolls horizontally")
  if (workspace.scrollWidth > workspace.clientWidth + 1)
    problems.push("workspace scrolls horizontally")
  if (sidebar.scrollWidth > sidebar.clientWidth + 1)
    problems.push("sidebar scrolls horizontally")

  const checkInside = (node, container, label) => {
    const outer = container.getBoundingClientRect()
    const inner = node.getBoundingClientRect()
    if (
      inner.width &&
      (inner.left < outer.left - 1 || inner.right > outer.right + 1)
    ) {
      problems.push(label + " crosses its container")
    }
  }
  for (const node of document.querySelectorAll(
    ".panel input, .panel select, .panel textarea, .panel button",
  )) {
    if (node.closest(".table-scroll")) continue
    checkInside(node, node.closest(".panel"), node.tagName)
    if (node.closest("label"))
      checkInside(node, node.closest("label"), "form control")
  }
  const pairs = [
    ["#interface-picker", ".link-summary", "picker and link status"],
    [
      ".incident-form input",
      ".incident-form textarea",
      "title and description",
    ],
  ]
  for (const [first, second, label] of pairs) {
    const a = document.querySelector(first)?.getBoundingClientRect()
    const b = document.querySelector(second)?.getBoundingClientRect()
    if (
      a &&
      b &&
      a.left < b.right - 1 &&
      b.left < a.right - 1 &&
      a.top < b.bottom - 1 &&
      b.top < a.bottom - 1
    ) {
      problems.push(label + " intersect")
    }
  }
  const comparison = document.querySelector(".incident-form select")
  const textMetrics =
    comparison && document.createElement("canvas").getContext("2d")
  if (textMetrics) {
    const style = getComputedStyle(comparison)
    textMetrics.font = style.fontSize + " " + style.fontFamily
    const arrow = 20
    const available =
      comparison.clientWidth -
      parseFloat(style.paddingLeft) -
      parseFloat(style.paddingRight) -
      arrow
    if (
      textMetrics.measureText(comparison.selectedOptions[0]?.textContent ?? "")
        .width >
      available + 1
    ) {
      problems.push("incident interface choice is clipped")
    }
  }
  const cols = (selector) => {
    const node = document.querySelector(selector)
    return node
      ? getComputedStyle(node).gridTemplateColumns.split(" ").length
      : 0
  }
  return {
    width,
    problems,
    dpi: devicePixelRatio,
    sidebar: Math.round(sidebar.getBoundingClientRect().width),
    preference: document.querySelector(".shell").dataset.sidebar,
    controls: cols(".overview-controls"),
    cards: cols(".overview-grid"),
    overview: cols(".overview-layout"),
    form: cols(".incident-form"),
  }
}

const root = resolve(".local", "layout-check")
await mkdir(root, { recursive: true })
const profile = await mkdtemp(join(root, "profile-"))
const port = await localPort()
const exe = resolve(values.exe)
const env = {
  ...process.env,
  WEBVIEW2_USER_DATA_FOLDER: profile,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
    "--remote-debugging-port=" + port + " --remote-debugging-address=127.0.0.1",
}
if (values.vpn) delete env.NETSCOPE_DISABLE_VPN
else env.NETSCOPE_DISABLE_VPN = "1"
const app = spawn(exe, { env, cwd: root, windowsHide: true, stdio: "ignore" })
await new Promise((ready, fail) => {
  app.once("spawn", ready).once("error", fail)
})

function win(...args) {
  return run(
    "pwsh.exe",
    [
      "-NoProfile",
      "-File",
      resolve("tests/layout-window.ps1"),
      "-AppId",
      String(app.pid),
      ...args.map(String),
    ],
    { windowsHide: true, timeout: 20000 },
  )
}

let cdp
let assertions = 0
try {
  cdp = await connect(port)
  const dom = async (fn, ...args) => {
    const { result, exceptionDetails } = await cdp.send("Runtime.evaluate", {
      expression:
        "(" +
        fn +
        ")(" +
        args
          .map((arg) =>
            typeof arg === "function" ? "(" + arg + ")" : JSON.stringify(arg),
          )
          .join(",") +
        ")",
      awaitPromise: true,
      returnByValue: true,
    })
    if (exceptionDetails)
      throw new Error("Layout inspection failed in WebView2")
    return result.value
  }
  const nav = async (name) => {
    await dom(async (name) => {
      document.querySelector('nav button[aria-label="' + name + '"]').click()
      await new Promise(requestAnimationFrame)
      if (document.querySelector("h1").textContent !== name)
        throw new Error("Navigation")
    }, name)
  }
  const choose = async (id, value) => {
    await dom(
      async (id, value) => {
        const node = document.getElementById(id)
        node.value = value
        node.dispatchEvent(new Event("change", { bubbles: true }))
        await new Promise(requestAnimationFrame)
      },
      id,
      value,
    )
  }

  await retry(
    () => dom(() => !!document.querySelector("#interface-picker")),
    "first interface snapshot",
  )
  if (values.vpn) {
    await nav("VPN")
    await retry(
      () =>
        dom(() =>
          [...document.querySelectorAll(".detail dd")].some(
            (element) => element.textContent === "MCP available",
          ),
        ),
      "installed VPN adapter",
    )
  }
  const assertGeometry = (result, label) => {
    assert.deepEqual(
      result.problems,
      [],
      label + " at " + result.width + " CSS px",
    )
    assertions++
  }
  async function checkPages(label, scale) {
    for (const theme of ["light", "dark"]) {
      for (const preference of ["expanded", "compact"]) {
        await nav("Settings")
        await choose("theme", theme)
        await choose("sidebar-mode", preference)
        assert.equal(
          await dom(
            () => getComputedStyle(document.documentElement).colorScheme,
          ),
          theme,
        )
        for (const page of pages) {
          await nav(page)
          const state = await dom(inspectLayout)
          assertGeometry(
            state,
            label + " / " + theme + " / " + preference + " / " + page,
          )
          if (scale !== undefined) assert.equal(state.dpi, scale)
          assert.equal(state.preference, preference)
          if (state.width <= 700 || preference === "compact")
            assert.equal(state.sidebar, 60)
          else if (state.width >= 800) assert.equal(state.sidebar, 190)
          if (page === "Overview" && state.width <= 610) {
            assert.deepEqual(
              [state.controls, state.cards, state.overview],
              [1, 1, 1],
            )
            assert.equal(
              await dom(() => !!document.querySelector(".link-summary")),
              true,
            )
          }
          if (page === "Incidents" && state.width <= 610)
            assert.equal(state.form, 1)
          if (page === "Settings")
            assert.deepEqual(
              await dom(() =>
                [
                  "minimize-to-tray",
                  "close-to-tray",
                  "incident-notifications",
                  "incident-hotkey-enabled",
                  "incident-hotkey",
                ].map((id) => {
                  const input = document.getElementById(id)
                  return [input?.type, input?.labels?.[0]?.textContent]
                }),
              ),
              [
                ["checkbox", "Minimize to tray"],
                ["checkbox", "Close to tray"],
                ["checkbox", "Incident notifications"],
                ["checkbox", "Global incident hotkey"],
                ["text", "Combination"],
              ],
            )
        }
      }
    }
  }

  for (const [width, height] of sizes) {
    const actual = JSON.parse(
      (await win("-Width", width, "-Height", height)).stdout,
    )
    assert.deepEqual(
      [actual.width, actual.height],
      [width, height],
      "Win32 client size",
    )
    await retry(
      () =>
        dom(
          (w, h) =>
            Math.abs(innerWidth - w) <= 1 && Math.abs(innerHeight - h) <= 1,
          Math.round((width * 96) / actual.dpi),
          Math.round((height * 96) / actual.dpi),
        ),
      "native WebView viewport",
    )
    await checkPages(width + "x" + height + " Win32")
    console.log("Native:", width, "x", height, "/ DPI", actual.dpi)
  }

  await nav("Settings")
  await choose("sidebar-mode", "expanded")
  for (const page of ["Overview", "Incidents"]) {
    await nav(page)
    await win("-Width", 600, "-Height", 740)
    await dom((read) => {
      const states = []
      const update = () => states.push(read())
      window.addEventListener("resize", update)
      window.endLayoutSweep = () => {
        window.removeEventListener("resize", update)
        return states
      }
    }, inspectLayout)
    await win("-Width", 1320, "-Height", 740, "-SweepFrom", 600)
    await win("-Width", 600, "-Height", 740, "-SweepFrom", 1320)
    const sweep = await dom(() => window.endLayoutSweep())
    assert.ok(new Set(sweep.map(({ width }) => width)).size >= 20)
    assert.ok(sweep.some(({ width }, index) => width < sweep[index - 1]?.width))
    assert.deepEqual(
      [...new Set(sweep.map(({ sidebar }) => sidebar))].sort((a, b) => a - b),
      [60, 190],
    )
    assert.deepEqual(
      [
        ...new Set(
          sweep.map((state) =>
            page === "Overview" ? state.controls : state.form,
          ),
        ),
      ].sort(),
      [1, 2],
    )
    assert.ok(sweep.every(({ preference }) => preference === "expanded"))
    for (const state of sweep) assertGeometry(state, "native resize / " + page)
    console.log("Resize:", page, "/", sweep.length, "native samples")
  }

  for (const scale of [1, 1.25, 1.5]) {
    for (const [width, height] of sizes) {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width: Math.floor(width / scale),
        height: Math.floor(height / scale),
        deviceScaleFactor: scale,
        mobile: false,
      })
      await checkPages(width + "x" + height + " emulated at " + scale, scale)
    }
    console.log("Emulated:", scale * 100 + "% /", sizes.length, "sizes")
  }

  if (values.screenshots) {
    await mkdir(values.screenshots, { recursive: true })
    for (const [name, width, height, theme] of [
      ["narrow", 600, 900, "dark"],
      ["medium", 900, 650, "light"],
      ["wide", 1920, 1080, "dark"],
    ]) {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: false,
      })
      await nav("Settings")
      await choose("theme", theme)
      await choose("sidebar-mode", "expanded")
      for (const page of ["Overview", "Incidents"]) {
        await nav(page)
        const title = await dom(() => {
          const option =
            document.querySelector("#interface-picker")?.selectedOptions[0]
          if (!option) return null
          const original = option.textContent
          option.textContent = "Automatic · name hidden"
          return original
        })
        const { data } = await cdp.send("Page.captureScreenshot", {
          format: "png",
          captureBeyondViewport: false,
        })
        await writeFile(
          join(values.screenshots, page.toLowerCase() + "-" + name + ".png"),
          Buffer.from(data, "base64"),
        )
        if (title !== null)
          await dom((text) => {
            document.querySelector(
              "#interface-picker",
            ).selectedOptions[0].textContent = text
          }, title)
      }
    }
  }
  console.log("Passed", assertions, "layout checks")
} finally {
  cdp?.close()
  if (app.exitCode === null) {
    await win("-Close").catch(() => {})
    await Promise.race([
      new Promise((done) => app.once("exit", done)),
      delay(3000),
    ])
    if (app.exitCode === null) app.kill()
  }
}
