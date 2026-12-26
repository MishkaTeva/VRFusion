using System;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.IO.Pipes;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

// Experimental only. FFmpeg tee writes a flushed framecrc record and then its
// flushed Annex B packet into the same stdout pipe. Never guess TCP boundaries.
public static class VrfusionFrameMarker
{
    const int MaxPacket = 8 * 1024 * 1024;
    static readonly byte[] AvcAud = {0, 0, 0, 1, 0x09, 0xf0};
    static readonly byte[] HevcAud = {0, 0, 0, 1, 0x46, 1, 0x50};
    static readonly Regex Record = new Regex(
        @"^0, *-?\d+, *-?\d+, *\d+, *(\d+), *0x([0-9a-fA-F]{8})(?:,.*)?$",
        RegexOptions.CultureInvariant | RegexOptions.Compiled);

    // The launcher gives us the fresh, exclusively owned Process stdout;
    // it does not read or dispose it until this task has joined. WinPS 5.1
    // creates a synchronous anonymous pipe; modern .NET may use an overlapped
    // FileStream. Only the synchronous path bypasses managed buffering.
    sealed class ProcessOutputReader : Stream
    {
        const uint FileTypePipe = 3;
        readonly Stream source;
        readonly SafeHandle pipe;
        readonly bool asynchronous;
        readonly CancellationToken cancellation;
        readonly byte[] scratch;
        GCHandle scratchPin;
        WaitHandle timer;
        WaitHandle[] waits;
        bool timerAttempted;
        bool disposed;

        [DllImport("kernel32.dll", SetLastError = true)]
        static extern uint GetFileType(SafeHandle file);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        static extern bool PeekNamedPipe(SafeHandle file, IntPtr buffer, uint size,
            IntPtr read, out uint available, IntPtr left);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        static extern bool ReadFile(SafeHandle file, IntPtr buffer, uint size,
            out uint read, IntPtr overlapped);

        // A per-reader high-resolution waitable timer avoids changing the
        // system-wide timer period. Unsupported Windows versions fall back
        // to the existing cancellation-aware wait.
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern SafeWaitHandle CreateWaitableTimerEx(IntPtr attributes, string name, uint flags, uint access);
        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        static extern bool SetWaitableTimer(SafeWaitHandle timer, ref long dueTime, int period,
            IntPtr completion, IntPtr argument, bool resume);

        sealed class PipeWaitTimer : WaitHandle {
            public PipeWaitTimer(SafeWaitHandle handle) { SafeWaitHandle = handle; }
        }

        void WaitForData()
        {
            if (!timerAttempted)
            {
                timerAttempted = true;
                SafeWaitHandle handle = null;
                WaitHandle candidateTimer = null;
                try
                {
                    handle = CreateWaitableTimerEx(IntPtr.Zero, null, 2, 0x00100002); // high resolution, synchronize + modify
                    if (handle != null && !handle.IsInvalid)
                    {
                        candidateTimer = new PipeWaitTimer(handle);
                        handle = null; // ownership transferred
                        // Publish only after every allocation succeeds. The optional
                        // high-resolution timer must never outlive a failed wait array.
                        var candidateWaits = new WaitHandle[] { cancellation.WaitHandle, candidateTimer };
                        waits = candidateWaits;
                        timer = candidateTimer;
                        candidateTimer = null;
                    }
                }
                catch (EntryPointNotFoundException) { }
                catch (OutOfMemoryException) { } // optional optimization; use the bounded fallback
                finally
                {
                    if (candidateTimer != null) candidateTimer.Dispose();
                    if (handle != null) handle.Dispose();
                }
            }
            if (timer != null)
            {
                long due = -10000; // relative 1 ms, units 100 ns
                if (SetWaitableTimer(timer.SafeWaitHandle, ref due, 0, IntPtr.Zero, IntPtr.Zero, false))
                {
                    WaitHandle.WaitAny(waits);
                    return;
                }
                timer.Dispose(); timer = null; waits = null;
            }
            cancellation.WaitHandle.WaitOne(1);
        }

        public ProcessOutputReader(Stream source, CancellationToken cancellation)
        {
            this.source = source;
            this.cancellation = cancellation;
            var file = source as FileStream;
            var pipeStream = source as PipeStream;
            if (file != null) { asynchronous = file.IsAsync; pipe = file.SafeFileHandle; }
            else if (pipeStream != null) { asynchronous = pipeStream.IsAsync; pipe = pipeStream.SafePipeHandle; }
            else throw new NotSupportedException("Expected fresh redirected process stdout.");
            if (pipe.IsInvalid || pipe.IsClosed || GetFileType(pipe) != FileTypePipe)
                throw new NotSupportedException("Expected a valid process stdout pipe.");
            if (!asynchronous)
            {
                // One bounded pin for the adapter lifetime. The caller's
                // adaptive frame buffer can grow without reallocating pins.
                scratch = new byte[64 * 1024];
                scratchPin = GCHandle.Alloc(scratch, GCHandleType.Pinned);
            }
        }

        static bool IsPipeEof(int error) { return error == 109 || error == 232 || error == 233; }

        public override int Read(byte[] buffer, int offset, int count)
        {
            if (disposed) throw new ObjectDisposedException("ProcessOutputReader");
            if (buffer == null) throw new ArgumentNullException("buffer");
            if (offset < 0 || count < 0 || offset > buffer.Length - count)
                throw new ArgumentOutOfRangeException();
            cancellation.ThrowIfCancellationRequested();
            if (count == 0) return 0;
            if (asynchronous)
            {
                int received = source.ReadAsync(buffer, offset, count, cancellation).GetAwaiter().GetResult();
                cancellation.ThrowIfCancellationRequested();
                return received;
            }
            while (true)
            {
                cancellation.ThrowIfCancellationRequested();
                uint available;
                if (!PeekNamedPipe(pipe, IntPtr.Zero, 0, IntPtr.Zero, out available, IntPtr.Zero))
                {
                    int error = Marshal.GetLastWin32Error();
                    if (IsPipeEof(error)) { cancellation.ThrowIfCancellationRequested(); return 0; }
                    throw new IOException("Cannot inspect FFmpeg stdout pipe.", new Win32Exception(error));
                }
                if (available != 0)
                {
                    // This is the only reader, so no other consumer can take
                    // these bytes between Peek and Read. Never start a read
                    // for bytes that have not arrived on a synchronous pipe.
                    cancellation.ThrowIfCancellationRequested();
                    uint received;
                    int error = 0;
                    if (!ReadFile(pipe, scratchPin.AddrOfPinnedObject(),
                        Math.Min((uint)Math.Min(count, scratch.Length), available), out received, IntPtr.Zero))
                        error = Marshal.GetLastWin32Error();
                    cancellation.ThrowIfCancellationRequested();
                    if (error != 0)
                    {
                        if (IsPipeEof(error)) return 0;
                        throw new IOException("Cannot read FFmpeg stdout pipe.", new Win32Exception(error));
                    }
                    if (received != 0)
                    {
                        Buffer.BlockCopy(scratch, 0, buffer, offset, (int)received);
                        return (int)received;
                    }
                    // A successful zero-byte pipe read is not proof of EOF.
                }
                WaitForData();
            }
        }

        // The launcher, not this adapter, owns the stream/pipe handle.
        protected override void Dispose(bool disposing)
        {
            if (!disposed)
            {
                disposed = true;
                if (scratchPin.IsAllocated) scratchPin.Free();
                if (disposing && timer != null) { timer.Dispose(); timer = null; waits = null; }
            }
            base.Dispose(disposing);
        }
        public override bool CanRead { get { return true; } }
        public override bool CanSeek { get { return false; } }
        public override bool CanWrite { get { return false; } }
        public override long Length { get { throw new NotSupportedException(); } }
        public override long Position { get { throw new NotSupportedException(); } set { throw new NotSupportedException(); } }
        public override long Seek(long offset, SeekOrigin origin) { throw new NotSupportedException(); }
        public override void Flush() { }
        public override void SetLength(long value) { throw new NotSupportedException(); }
        public override void Write(byte[] buffer, int offset, int count) { throw new NotSupportedException(); }
    }

    public static Task Start(Stream source, TcpClient destination, string host, int port, bool hevc)
    {
        return Start(source, destination, host, port, hevc, CancellationToken.None);
    }

    public static Task Start(Stream source, TcpClient destination, string host, int port, bool hevc, CancellationToken cancellationToken)
    {
        return StartCore(source, destination, host, port, hevc, cancellationToken, false);
    }

    public static Task StartProcessOutput(Stream source, TcpClient destination, string host, int port, bool hevc, CancellationToken cancellationToken)
    {
        return StartCore(source, destination, host, port, hevc, cancellationToken, true);
    }

    static Task StartCore(Stream source, TcpClient destination, string host, int port, bool hevc,
        CancellationToken cancellationToken, bool processOutput)
    {
        return Task.Factory.StartNew(() =>
        {
            CancellationTokenRegistration registration = default(CancellationTokenRegistration);
            ProcessOutputReader adapter = null;
            try
            {
                cancellationToken.ThrowIfCancellationRequested();
                registration = cancellationToken.Register(() => { try { destination.Close(); } catch (ObjectDisposedException) { } });
                cancellationToken.ThrowIfCancellationRequested();
                if (processOutput && Environment.OSVersion.Platform == PlatformID.Win32NT)
                {
                    adapter = new ProcessOutputReader(source, cancellationToken);
                    source = adapter;
                }
                var connect = destination.ConnectAsync(host, port);
                connect.ContinueWith(t => { var _ = t.Exception; },
                    TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously);
                int completed = Task.WaitAny(new Task[] { connect }, 2000, cancellationToken);
                if (completed < 0) throw new IOException("Phone video connection timed out.");
                connect.GetAwaiter().GetResult();
                cancellationToken.ThrowIfCancellationRequested();
                destination.NoDelay = true;
                destination.SendTimeout = 2000;
                Relay(source, destination.GetStream(), hevc, cancellationToken);
                cancellationToken.ThrowIfCancellationRequested();
            }
            catch (Exception error)
            {
                if (error is IOException || error is SocketException || error is ObjectDisposedException || error is OperationCanceledException)
                    cancellationToken.ThrowIfCancellationRequested();
                throw;
            }
            finally {
                try { if (adapter != null) adapter.Dispose(); }
                finally { registration.Dispose(); }
            }
        }, cancellationToken, TaskCreationOptions.LongRunning, TaskScheduler.Default);
    }

    public static int Relay(Stream source, Stream destination, bool hevc)
    {
        return Relay(source, destination, hevc, CancellationToken.None);
    }

    public static int Relay(Stream source, Stream destination, bool hevc, CancellationToken cancellationToken)
    {
        byte[] line = new byte[4096], packet = new byte[64 * 1024];
        byte[] aud = hevc ? HevcAud : AvcAud;
        int frames = 0;
        // Do not dispose the process-owned stream here; the launcher owns its lifetime.
        var input = new BufferedStream(source, 64 * 1024);
        while (!cancellationToken.IsCancellationRequested)
        {
            int n = 0;
            for (;;)
            {
                cancellationToken.ThrowIfCancellationRequested();
                int ch = input.ReadByte();
                cancellationToken.ThrowIfCancellationRequested();
                if (ch < 0 && n == 0) return frames;
                if (ch < 0 || n == line.Length) throw new InvalidDataException("Incomplete FFmpeg frame header.");
                if (ch == '\n') break;
                line[n++] = (byte)ch;
            }
            if (n != 0 && line[n - 1] == '\r') --n;
            if (n != 0 && line[0] == '#') continue;
            int size;
            uint checksum;
            Match record = Record.Match(Encoding.ASCII.GetString(line, 0, n));
            if (!record.Success ||
                !int.TryParse(record.Groups[1].Value, NumberStyles.None, CultureInfo.InvariantCulture, out size) ||
                size < 4 || size > MaxPacket ||
                !uint.TryParse(record.Groups[2].Value, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out checksum))
                throw new InvalidDataException("Invalid FFmpeg frame header.");
            if (size + aud.Length > packet.Length)
                packet = new byte[Math.Min(MaxPacket + aud.Length, Math.Max(packet.Length * 2, size + aud.Length))];
            for (int offset = 0; offset < size;)
            {
                cancellationToken.ThrowIfCancellationRequested();
                int read = input.Read(packet, offset, size - offset);
                cancellationToken.ThrowIfCancellationRequested();
                if (read == 0) throw new EndOfStreamException("Truncated FFmpeg frame payload.");
                offset += read;
            }
            // framecrc writes Adler-32 with an initial value of zero. Compare before
            // forwarding any bytes, even if a future FFmpeg reorders or transforms them.
            if (Checksum(packet, size) != checksum ||
                packet[0] != 0 || packet[1] != 0 ||
                (packet[2] != 1 && (size < 5 || packet[2] != 0 || packet[3] != 1)))
                throw new InvalidDataException("FFmpeg frame does not match its Annex B record.");
            Buffer.BlockCopy(aud, 0, packet, size, aud.Length);
            cancellationToken.ThrowIfCancellationRequested();
            destination.Write(packet, 0, size + aud.Length);
            ++frames;
        }
        cancellationToken.ThrowIfCancellationRequested();
        return frames;
    }

    static uint Checksum(byte[] packet, int size)
    {
        uint a = 0, b = 0;
        for (int i = 0; i < size;)
        {
            int end = Math.Min(i + 4096, size);
            for (; i < end; i++) { a += packet[i]; b += a; }
            a %= 65521;
            b %= 65521;
        }
        return (b << 16) | a;
    }
}
