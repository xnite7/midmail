// Detects one-time-code fields and offers the newest code from midmail. Never fills without a click.
(() => {
  if (window.__midmailOtp) return;
  window.__midmailOtp = true;

  const NAME_RE = /otp|one[-_ ]?time|verif|passcode|security[-_ ]?code|2fa|mfa|totp|sms[-_ ]?code|auth[-_ ]?code|confirm[-_ ]?code|pin|رمز|كود|التحقق/i;
  const SKIP_TYPES = new Set(["password", "email", "search", "url", "checkbox", "radio", "file", "hidden", "submit", "button", "date"]);

  function attrText(el) {
    return [el.name, el.id, el.placeholder, el.getAttribute("aria-label"), el.getAttribute("data-testid"), el.className]
      .filter(Boolean).join(" ");
  }

  function isOtpInput(el) {
    if (!(el instanceof HTMLInputElement) || el.disabled || el.readOnly) return false;
    const type = (el.type || "text").toLowerCase();
    if (SKIP_TYPES.has(type)) return false;
    const ac = (el.autocomplete || "").toLowerCase();
    if (ac.includes("one-time-code")) return true;
    const max = parseInt(el.maxLength, 10);
    if (max > 0 && max <= 8 && NAME_RE.test(attrText(el))) return true;
    if (!(max > 0) && NAME_RE.test(attrText(el)) && /code|otp|pin|verif|رمز|كود/i.test(attrText(el))) return true;
    // split boxes: several 1-char inputs next to each other
    if (max === 1 && groupOf(el).length >= 4) return true;
    return false;
  }

  function groupOf(el) {
    const parent = el.closest("form") || el.parentElement?.parentElement || el.parentElement;
    if (!parent) return [el];
    const boxes = [...parent.querySelectorAll("input")].filter(
      (i) => parseInt(i.maxLength, 10) === 1 && !i.disabled && (i.type === "text" || i.type === "tel" || i.type === "number")
    );
    return boxes.length >= 4 && boxes.includes(el) ? boxes : [el];
  }

  function setValue(input, value) {
    const proto = Object.getPrototypeOf(input);
    const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
    if (setter) setter.call(input, value); else input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }

  function fill(input, code) {
    const boxes = groupOf(input);
    if (boxes.length >= 4) {
      const chars = [...code.replace(/\s|-/g, "")];
      boxes.forEach((b, i) => { if (chars[i] !== undefined) setValue(b, chars[i]); });
      boxes[Math.min(chars.length, boxes.length) - 1]?.focus();
    } else {
      setValue(input, code.replace(/\s|-/g, ""));
    }
  }

  // ---- chip UI (shadow DOM so page CSS can't touch it) ----
  let host = null, current = null, hideTimer = null;

  function ago(s) { return s < 60 ? `${s}s ago` : `${Math.round(s / 60)}m ago`; }

  function showChip(input, otps) {
    hideChip();
    host = document.createElement("div");
    host.style.cssText = "all:initial;position:fixed;z-index:2147483647;";
    const root = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = `
      .wrap{display:flex;flex-direction:column;gap:4px;font:13px system-ui,-apple-system,Segoe UI,sans-serif}
      button{all:unset;cursor:pointer;display:flex;align-items:center;gap:10px;padding:8px 12px;border-radius:12px;
        background:#15151c;color:#f2f2f7;box-shadow:0 6px 24px rgba(0,0,0,.35);border:1px solid #2a2a36;min-width:190px}
      button:hover{background:#1e1e29;border-color:#7c6cff}
      .code{font:600 15px ui-monospace,Consolas,monospace;letter-spacing:.12em}
      .meta{color:#9a9ab0;font-size:11px;margin-left:auto}
      .tag{font-size:10px;color:#7c6cff}`;
    root.appendChild(style);
    const wrap = document.createElement("div");
    wrap.className = "wrap";
    otps.slice(0, 3).forEach((o) => {
      const b = document.createElement("button");
      const code = document.createElement("span"); code.className = "code"; code.textContent = o.code;
      const who = document.createElement("span"); who.textContent = o.issuer || "Email";
      const meta = document.createElement("span"); meta.className = "meta"; meta.textContent = ago(o.age_secs);
      b.append("✉ ", code, who, meta);
      // mousedown (not click) so the input keeps focus and blur never hides us first
      b.addEventListener("mousedown", (e) => {
        e.preventDefault();
        fill(input, o.code);
        hideChip();
      });
      wrap.appendChild(b);
    });
    root.appendChild(wrap);
    document.documentElement.appendChild(host);
    current = input;
    position();
  }

  function position() {
    if (!host || !current) return;
    const r = current.getBoundingClientRect();
    const h = host.getBoundingClientRect();
    const below = r.bottom + 6;
    const top = below + h.height > innerHeight ? Math.max(4, r.top - h.height - 6) : below;
    host.style.left = Math.max(4, Math.min(r.left, innerWidth - 220)) + "px";
    host.style.top = top + "px";
  }

  function hideChip() {
    clearTimeout(hideTimer);
    host?.remove();
    host = null; current = null;
  }

  async function offer(input) {
    let resp;
    try {
      resp = await chrome.runtime.sendMessage({ type: "get_otps", host: location.hostname });
    } catch { return; }
    if (!resp || !resp.otps || !resp.otps.length) return;
    if (document.activeElement !== input && !groupOf(input).includes(document.activeElement)) return;
    showChip(input, resp.otps);
  }

  document.addEventListener("focusin", (e) => {
    const t = e.target;
    if (isOtpInput(t)) offer(t);
  }, true);

  document.addEventListener("focusout", () => {
    hideTimer = setTimeout(hideChip, 150);
  }, true);

  addEventListener("scroll", position, true);
  addEventListener("resize", position);
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") hideChip(); }, true);

  // field already focused when the page loaded (autofocus)
  if (isOtpInput(document.activeElement)) offer(document.activeElement);
})();
