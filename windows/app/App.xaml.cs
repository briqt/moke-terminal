// Copyright (C) 2026 briqt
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
        // Setup checks for this object. Each instance keeps a handle until process exit.
        Native.CreateMutex(0, 0, "com.mokelabs.terminal.running");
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
