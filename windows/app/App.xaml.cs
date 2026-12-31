// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;

namespace MokeTerminal;

public partial class App : Application
{
    private Host? host;
    private MainWindow? window;
    internal static Task<bool> Diagnostics { get; }

    static App() => Diagnostics = Task.Run(CrashHandling.Install);

    public App()
    {
        UnhandledException += (_, e) =>
        {
            if (Diagnostics.IsCompletedSuccessfully && Diagnostics.Result) CrashHandling.Record(e.Exception);
        };
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Native.SetCurrentProcessExplicitAppUserModelID("com.mokelabs.terminal");
        host ??= Host.Create(Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread());
        if (host == null) { Exit(); return; }
        window ??= new MainWindow(host);
        window.Launch();
    }
}
