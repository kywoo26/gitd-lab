// Timing helpers for the Defender calibration (bench/windows/*.ps1).
// Compiled with Add-Type. Every function returns nanoseconds from Stopwatch.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Threading;

public static class Bench
{
    static long Ns(long ticks) { return (long)(ticks * 1e9 / Stopwatch.Frequency); }

    // One shared random buffer; each file takes a different slice so contents (and hashes) differ.
    static byte[] master;
    public static void InitData(int megabytes)
    {
        master = new byte[megabytes * 1024 * 1024];
        RandomNumberGenerator.Fill(master);
    }

    // Start a child, wait for it, return {elapsed ns, exit code}. Output goes to `stdout` (one string).
    public static long[] Run(string exe, string[] args, string cwd, string[] env, out string stdout)
    {
        var psi = new ProcessStartInfo(exe)
        {
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            WorkingDirectory = cwd ?? Environment.CurrentDirectory,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        if (env != null)
            foreach (var kv in env)
            {
                int i = kv.IndexOf('=');
                if (i < 0) psi.Environment.Remove(kv); // "NAME" alone unsets it
                else psi.Environment[kv.Substring(0, i)] = kv.Substring(i + 1);
            }
        long t0 = Stopwatch.GetTimestamp();
        using (var p = Process.Start(psi))
        {
            p.ErrorDataReceived += (s, e) => { };
            p.BeginErrorReadLine();
            string o = p.StandardOutput.ReadToEnd();
            p.WaitForExit();
            long t1 = Stopwatch.GetTimestamp();
            stdout = o;
            return new long[] { Ns(t1 - t0), p.ExitCode };
        }
    }

    // Create a file of `size` bytes. Returns {create+write ns, close ns}.
    public static long[] WriteFile(string path, long size, int slice)
    {
        long off = ((long)slice * 4099) % (master.Length - size >= 0 ? master.Length - size + 1 : 1);
        long t0 = Stopwatch.GetTimestamp();
        var fs = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1 << 16, FileOptions.None);
        fs.Write(master, (int)off, (int)size);
        long t1 = Stopwatch.GetTimestamp();
        fs.Dispose();
        long t2 = Stopwatch.GetTimestamp();
        return new long[] { Ns(t1 - t0), Ns(t2 - t1) };
    }

    // Open for reading, optionally read it all, close. Returns {open ns, read ns, close ns}.
    public static long[] OpenFile(string path, bool readAll)
    {
        long t0 = Stopwatch.GetTimestamp();
        var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite, 1 << 16, FileOptions.None);
        long t1 = Stopwatch.GetTimestamp();
        if (readAll)
        {
            var buf = new byte[1 << 20];
            while (fs.Read(buf, 0, buf.Length) > 0) { }
        }
        long t2 = Stopwatch.GetTimestamp();
        fs.Dispose();
        long t3 = Stopwatch.GetTimestamp();
        return new long[] { Ns(t1 - t0), Ns(t2 - t1), Ns(t3 - t2) };
    }

    // Open (and close) every path with `threads` workers. Returns per-open ns for each path,
    // followed by the wall time of the whole batch as the last element.
    public static long[] OpenMany(string[] paths, int threads)
    {
        var per = new long[paths.Length + 1];
        int next = -1;
        var workers = new Thread[threads];
        long t0 = Stopwatch.GetTimestamp();
        for (int w = 0; w < threads; w++)
        {
            workers[w] = new Thread(() =>
            {
                int i;
                while ((i = Interlocked.Increment(ref next)) < paths.Length)
                {
                    long a = Stopwatch.GetTimestamp();
                    var fs = new FileStream(paths[i], FileMode.Open, FileAccess.Read, FileShare.ReadWrite, 1 << 12, FileOptions.None);
                    long b = Stopwatch.GetTimestamp();
                    fs.Dispose();
                    per[i] = Ns(b - a);
                }
            });
            workers[w].Start();
        }
        foreach (var t in workers) t.Join();
        per[paths.Length] = Ns(Stopwatch.GetTimestamp() - t0);
        return per;
    }
}
