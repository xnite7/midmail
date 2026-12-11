// Service worker: the only place that talks to the native host.
const HOST = "com.midmail.host";

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.type === "get_otps") {
    chrome.runtime.sendNativeMessage(HOST, { type: "get_otps", host: msg.host || "" }, (resp) => {
      if (chrome.runtime.lastError) {
        sendResponse({ otps: [], error: chrome.runtime.lastError.message });
      } else {
        sendResponse(resp || { otps: [] });
      }
    });
    return true; // async response
  }
});
