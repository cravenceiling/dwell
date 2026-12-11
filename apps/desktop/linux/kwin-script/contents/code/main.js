// Calls dev.cravenceiling.Dwell.Focus.Report(app_id) on Dwell whenever focus changes. KWin scripts
// cannot answer D-Bus calls, so Dwell cannot ask. Only the app id is sent: the window title
// is never read, because a private browser window shows its page title there.

function report(window) {
    callDBus("dev.cravenceiling.Dwell.Focus", "/dev/cravenceiling/Dwell/Focus", "dev.cravenceiling.Dwell.Focus", "Report",
             window ? String(window.resourceClass) : "");
}

workspace.windowActivated.connect(report);
report(workspace.activeWindow);
