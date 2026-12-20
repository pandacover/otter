using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

namespace Zero.Bench
{
    // PROCESS_MEMORY_COUNTERS_EX2. Private working set excludes shared pages.
    // Deliberately fail if the OS can't return EX2 rather than substituting commit.
    [StructLayout(LayoutKind.Sequential)]
    public struct Counters
    {
        public uint Size, PageFaultCount;
        public UIntPtr PeakWorkingSetSize, WorkingSetSize;
        public UIntPtr PeakPagedPool, PagedPool, PeakNonpagedPool, NonpagedPool;
        public UIntPtr PagefileUsage, PeakPagefileUsage, PrivateUsage, PrivateWorkingSetSize;
        public ulong SharedCommitUsage;
    }

    public static class Native
    {
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool K32GetProcessMemoryInfo(IntPtr process, ref Counters data, uint size);
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern IntPtr OpenProcess(uint access, bool inherit, int id);
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr handle);
        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr handle);
        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr handle);
        private delegate bool Visit(IntPtr window, IntPtr state);
        [DllImport("user32.dll")]
        private static extern bool EnumWindows(Visit visit, IntPtr state);
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
        [StructLayout(LayoutKind.Sequential)]
        private struct Rect { public int left, top, right, bottom; }
        [DllImport("user32.dll")]
        private static extern bool GetClientRect(IntPtr window, out Rect bounds);

        public static Counters Read(int id)
        {
            const uint QueryLimitedInformation = 0x1000;
            var handle = OpenProcess(QueryLimitedInformation, false, id);
            if (handle == IntPtr.Zero) throw new Win32Exception();
            try
            {
                var data = new Counters {
                    Size = (uint)Marshal.SizeOf(typeof(Counters)),
                    PrivateWorkingSetSize = UIntPtr.Zero
                };
                if (!K32GetProcessMemoryInfo(handle, ref data, data.Size)) throw new Win32Exception();
                if (data.PrivateWorkingSetSize == UIntPtr.Zero && data.WorkingSetSize != UIntPtr.Zero)
                    throw new InvalidOperationException("Private working set unavailable for PID " + id);
                return data;
            }
            finally { CloseHandle(handle); }
        }

        public static bool Visible(Process process)
        {
            // The tray's event-loop helper can become MainWindowHandle after
            // WebView2 exits. Look for an actual visible client surface.
            bool found = false;
            EnumWindows(delegate(IntPtr window, IntPtr unused) {
                int pid;
                Rect r;
                GetWindowThreadProcessId(window, out pid);
                if (pid == process.Id && IsWindowVisible(window) && !IsIconic(window)
                    && GetClientRect(window, out r) && r.right > 1 && r.bottom > 1)
                    found = true;
                return !found;
            }, IntPtr.Zero);
            return found;
        }

        // Scope all settings to this child. No environment changes in the caller.
        public static Process Start(string exe, string mode, string dir, string profile, out double readyMs, int timeoutSeconds)
        {
            var info = new ProcessStartInfo(exe) {
                UseShellExecute = false, WorkingDirectory = dir, CreateNoWindow = true
            };
            info.EnvironmentVariables["ZERO_BENCH"] = mode;
            info.EnvironmentVariables["ZERO_BENCH_DIR"] = dir;
            info.EnvironmentVariables["WEBVIEW2_USER_DATA_FOLDER"] = profile;
            string marker = System.IO.Path.Combine(dir, "ready");
            var timer = Stopwatch.StartNew();
            var process = Process.Start(info);
            while (!System.IO.File.Exists(marker))
            {
                if (process.HasExited)
                    throw new InvalidOperationException("Zero exited before ready, code " + process.ExitCode);
                if (timer.Elapsed.TotalSeconds > timeoutSeconds)
                {
                    System.IO.File.WriteAllText(System.IO.Path.Combine(dir, "quit"), "");
                    throw new TimeoutException("No ready marker from PID " + process.Id + ". Check the benchmark contract.");
                }
                Thread.Sleep(1);
            }
            readyMs = timer.Elapsed.TotalMilliseconds;
            return process;
        }
    }
}
