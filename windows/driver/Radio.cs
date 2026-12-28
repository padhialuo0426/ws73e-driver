// SPDX-License-Identifier: GPL-2.0-only
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;

namespace WS73E
{
    // Distinct from a radio command timeout. Only an empty configuration
    // exchange with a responsive BSP is eligible for firmware recovery.
    internal sealed class ConfigurationStalledException : TimeoutException
    {
        internal ConfigurationStalledException(Exception cause)
            : base("BSLE 2/2 missing after one retry (BSP ready=True, bulk IN packets=0).", cause) { }
    }

    // One synchronous owner per USB interface. BLE uses H4, SLE uses DLI.
    public sealed partial class Dongle
    {
        const byte Ble = 7, Sle = 8, Platform = 9, Bsle = 10;
        const byte HostWork = 14; // WS73 SDK hcc_cfg_comm.h: H2D_MSG_HOST_WORK
        const byte BspReady = 31; // H2D_MSG_BSP_READY, reply bit 0 on interrupt IN
        readonly byte[] rxBuffer = new byte[20480];
        readonly byte[] smallTx = new byte[128];
        readonly byte[] descriptor = new byte[36];
        public long UsbPackets { get; private set; }
        public int InvalidPackets { get; private set; }
        public int PeakPending { get; private set; }
        public int ConfigurationRetries { get; private set; }
        int sequence;
        int queue = -1;
        bool ready;
        readonly List<Packet> pending = new List<Packet>();

        class Packet
        {
            public byte Queue;
            public byte[] Data;
        }

        static void Put(byte[] buf, int offset, int value)
        {
            Buffer.BlockCopy(BitConverter.GetBytes(value), 0, buf, offset, 4);
        }
        static int Word(byte[] buf, int offset) { return BitConverter.ToUInt16(buf, offset); }

        void DescriptorOut(int type, byte channel)
        {
            var msg = descriptor;
            Put(msg, 0, 3);
            Put(msg, 8, sequence++);
            Put(msg, 12, type);
            msg[16] = channel;
            Write(msg);
        }

        void Send(byte channel, byte type, byte[] payload)
        {
            if (Bootloader) throw new InvalidOperationException("Firmware required");
            if (payload.Length > 4096) throw new ArgumentOutOfRangeException("payload");
            if (queue != channel)
            {
                queue = -1;
                try { DescriptorOut(1, channel); }
                catch (Win32Exception ex)
                {
                    // After a warm reset REV_0318 can survive with bulk OUT asleep.
                    // Repeat only the initial platform queue selector, never data.
                    if (ready || channel != Platform || ex.NativeErrorCode != 121) throw;
                    Control(HostWork);
                    System.Threading.Thread.Sleep(50);
                    DescriptorOut(1, channel);
                }
                DescriptorOut(0, 0);
                queue = channel;
            }
            int size = 64 + Math.Max(64, (payload.Length + 11) & ~7);
            var frame = size == smallTx.Length ? smallTx : new byte[size];
            if (frame == smallTx) Array.Clear(frame, 0, size);
            Put(frame, 4, frame.Length);
            Put(frame, 8, sequence++);
            frame[64] = type;
            frame[65] = channel;
            int length = payload.Length + (channel == Ble || channel == Sle ? 0 : 4);
            frame[66] = (byte)length;
            frame[67] = (byte)(length >> 8);
            payload.CopyTo(frame, 68);
            try { Write(frame); }
            catch { queue = -1; throw; }
        }

        void ReceivePacket()
        {
            byte[] frame = rxBuffer;
            int count = ReadInto(0x81, frame);
            UsbPackets++;
            if (count < 92 || BitConverter.ToInt32(frame, 0) != 2 ||
                BitConverter.ToInt32(frame, 4) != count)
            {
                InvalidPackets++;
                return;
            }
            int offset = 92;
            for (int i = 0; i < 24; i++)
            {
                int size = Word(frame, 12 + 2 * i);
                if (size == 0) break;
                if (size < 4 || size > count - offset) throw new InvalidDataException("HCC slot size");
                int length = Word(frame, offset + 2);
                byte channel = frame[offset + 1];
                if (length > size - 4) InvalidPackets++;
                else if (channel == Ble || channel == Sle || channel == Bsle)
                {
                    var data = new byte[length];
                    Buffer.BlockCopy(frame, offset + 4, data, 0, length);
                    // Account exactly once, before queuing for Wait() or Pump().
                    if (channel == Sle && sleFlow != null) sleFlow.DliEvent(data);
                    if (channel == Ble && bleFlow != null) bleFlow.HciEvent(data);
                    if (pending.Count >= 512) throw new IOException("HCC receive queue overflow");
                    pending.Add(new Packet { Queue = channel, Data = data });
                    PeakPending = Math.Max(PeakPending, pending.Count);
                }
                offset += size;
            }
        }

        // A streaming client owns both radios. Consume completion events as well
        // as ACL data so the synchronous command queue stays bounded.
        public void Pump(Action<bool, byte[]> receive)
        {
            if (pending.Count == 0)
            {
                try { ReceivePacket(); }
                catch (TimeoutException) { return; }
            }
            foreach (var packet in pending)
                if (packet.Queue == Ble || packet.Queue == Sle)
                    receive(packet.Queue == Sle, packet.Data);
            pending.Clear();
        }

        byte[] Wait(byte channel, Predicate<byte[]> matches, string label, int milliseconds)
        {
            var timer = Stopwatch.StartNew();
            do
            {
                int index = pending.FindIndex(p => p.Queue == channel && matches(p.Data));
                if (index >= 0)
                {
                    byte[] data = pending[index].Data;
                    pending.RemoveAt(index);
                    return data;
                }
                try { ReceivePacket(); }
                catch (TimeoutException) { }
            } while (timer.ElapsedMilliseconds < milliseconds);
            throw new TimeoutException("Waiting for " + label);
        }

        void Ack(int tag, int action)
        {
            Wait(Bsle, p => p.Length >= 8 && Word(p, 0) == tag && BitConverter.ToInt32(p, 4) == action,
                 "BSLE " + tag + "/" + action, 2200);
        }

        void ConfigureBsle(byte[] config)
        {
            long before = UsbPackets;
            Send(Bsle, 0x50, config);
            try { Ack(2, 2); return; }
            catch (TimeoutException) { }

            // Probe the independent interrupt path. BSP ready is diagnostic
            // only: the radio still requires a real bulk configuration ACK.
            bool bsp = false;
            try
            {
                Control(BspReady);
                byte[] reply = Read(0x83, 8);
                bsp = reply.Length == 8 && (reply[0] & 1) != 0;
            }
            catch (TimeoutException) { }
            catch (Win32Exception ex) { if (ex.NativeErrorCode != 121) throw; }

            // Force a queue selection and aggregation reset. Only this fixed
            // configuration is idempotent, never replay a radio command or ACL.
            ConfigurationRetries++;
            queue = -1;
            Send(Bsle, 0x50, config);
            try { Ack(2, 2); }
            catch (TimeoutException ex)
            {
                queue = -1;
                if (bsp && UsbPackets == before) throw new ConfigurationStalledException(ex);
                throw new TimeoutException(String.Format(
                    "BSLE 2/2 missing after one retry (BSP ready={0}, bulk IN packets={1}). " +
                    "Controller not ready. If this persists, disconnect USB power and reconnect.",
                    bsp, UsbPackets - before), ex);
            }
        }

        public void Start()
        {
            if (ready) return;
            if (Bootloader) throw new InvalidOperationException("Run boot first");
            try { ConfigureRadio(); }
            catch (ConfigurationStalledException)
            {
                if (!TryReopenAfterStall()) throw;
                ConfigureRadio();
                FirmwareRecovered = true;
            }
            ready = true;
        }

        void ConfigureRadio()
        {
            try { Read(0x83, 8); } catch (TimeoutException) { }
            queue = -1;
            var platform = new byte[28];
            new byte[] {0, 0, 4, 0, 0x15, 0xa2}.CopyTo(platform, 0);
            Send(Platform, 0x19, platform);
            // SDK 1.10.113 USB E profile from ws73e_usb_e_config.
            var config = new byte[796];
            byte[] prefix = {
                0x00, 0x00, 0x98, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x2c, 0x01, 0x00, 0x00, 0x1e, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
                0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00,
                0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00,
                0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x14, 0x00, 0x0a, 0x00,
                0x32, 0x00, 0x20, 0x00, 0x46, 0x00, 0x40, 0x00, 0x4a, 0x00, 0x00, 0x00,
                0x01, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x06, 0x00, 0x4b, 0x00,
                0x06, 0x00, 0x4c, 0x00, 0x06, 0x00, 0x4d, 0x00, 0x0e, 0x00, 0x4e, 0x00,
                0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1f,
            };
            prefix.CopyTo(config, 0);
            ConfigureBsle(config);
        }

        public void Radio(bool sle, bool enable)
        {
            Start();
            int action = (sle ? 2 : 0) + (enable ? 0 : 1);
            queue = -1;
            Control(new byte[] {25, 26, 29, 30}[action]);
            Ack(4, action);
            if (!enable)
            {
                pending.RemoveAll(p => p.Queue == (sle ? Sle : Ble));
                if (sle) sleFlow = null;
                else bleFlow = null;
            }
        }

        public void WriteDli(byte[] data) { WriteRadio(true, data); }
        public void WriteHci(byte[] data) { WriteRadio(false, data); }
        public byte[] ReadDli(Predicate<byte[]> matches, int timeout)
        {
            return Wait(Sle, matches, "SLE frame", timeout);
        }
        public byte[] ReadHci(Predicate<byte[]> matches, int timeout)
        {
            return Wait(Ble, matches, "BLE frame", timeout);
        }

        public byte[] Dli(int opcode, byte[] data, bool asynchronous = false)
        {
            byte[] header = {0xa1, (byte)opcode, (byte)(opcode >> 8), (byte)data.Length, (byte)(data.Length >> 8)};
            WriteDli(header.Concat(data).ToArray());
            string label = "DLI " + opcode.ToString("X4");
            for (int i = 0; i < 2; i++)
            {
                var reply = Wait(Sle, p => p.Length >= 9 && p[0] == 0xa2 && Word(p, 3) == p.Length - 5 &&
                    (Word(p, 1) == 1 || Word(p, 1) == 2) && Word(p, 5) == opcode, label, 3000);
                if (reply[8] != 0) throw new IOException(label + " status " + reply[8]);
                if (asynchronous || reply[1] == 2) return reply.Skip(9).ToArray();
            }
            throw new IOException(label + " missing completion");
        }

        public byte[] Hci(int opcode, params byte[] data)
        {
            if (data.Length > 255) throw new ArgumentOutOfRangeException("data");
            byte[] header = {1, (byte)opcode, (byte)(opcode >> 8), (byte)data.Length};
            WriteHci(header.Concat(data).ToArray());
            string label = "HCI " + opcode.ToString("X4");
            var reply = Wait(Ble, p => p.Length >= 7 && p[0] == 4 && p[2] == p.Length - 3 &&
                ((p[1] == 0x0e && Word(p, 4) == opcode) || (p[1] == 0x0f && Word(p, 5) == opcode)), label, 3000);
            byte status = reply[1] == 0x0e ? reply[6] : reply[3];
            if (status != 0) throw new IOException(label + " status " + status);
            return reply.Skip(7).ToArray();
        }
    }
}
