// Opens the USBuddy Side Panel when the user clicks the extension icon.
// No default_popup is declared in manifest.json so openPanelOnActionClick works
// cleanly without a separate popup window.

chrome.runtime.onInstalled.addListener(async () => {
  try {
    await chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true });
  } catch (err) {
    console.warn("USBuddy: setPanelBehavior failed:", err);
  }
});

chrome.action.onClicked.addListener(async (tab) => {
  if (tab.windowId !== undefined) {
    try {
      await chrome.sidePanel.open({ windowId: tab.windowId });
    } catch (err) {
      console.warn("USBuddy: sidePanel.open failed:", err);
    }
  }
});
