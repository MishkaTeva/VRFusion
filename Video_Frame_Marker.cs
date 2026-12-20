using System;
using System.Globalization;
using System.IO;
using System.Net.Sockets;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;

// Experimental only. FFmpeg tee writes a flushed framecrc record and then its
// flushed Annex B packet into the same stdout pipe. Never guess TCP boundaries.
public static class VrfusionFrameMarker
{
    const int MaxPacket = 8 * 1024 * 1024;
    static readonly byte[] AvcAud = {0, 0, 0, 1, 0x09, 0xf0};
    static readonly byte[] HevcAud = {0, 0, 0, 1, 0x46, 1, 0x50};
    static readonly Regex Record = new Regex(
        @"^0, *-?\d+, *-?\d+, *\d+, *(\d+), *0x([0-9a-fA-F]{8})(?:,.*)?$",
        RegexOptions.CultureInvariant);

    public static Task Start(Stream source, TcpClient destination, string host, int port, bool hevc)
    {
        return Task.Run(() =>
        {
            var connect = destination.ConnectAsync(host, port);
            if (!connect.Wait(2000)) throw new IOException("Phone video connection timed out.");
            destination.NoDelay = true;
            destination.SendTimeout = 2000;
            Relay(source, destination.GetStream(), hevc);
        });
    }

    public static int Relay(Stream source, Stream destination, bool hevc)
    {
        byte[] line = new byte[4096], packet = new byte[64 * 1024];
        byte[] aud = hevc ? HevcAud : AvcAud;
        int frames = 0;
        // Do not dispose the process-owned stream here; the launcher owns its lifetime.
        var input = new BufferedStream(source, 64 * 1024);
        while (true)
        {
            int n = 0;
            for (;;)
            {
                int ch = input.ReadByte();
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
                int read = input.Read(packet, offset, size - offset);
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
            destination.Write(packet, 0, size + aud.Length);
            ++frames;
        }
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
