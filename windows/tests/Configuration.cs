// SPDX-License-Identifier: GPL-2.0-only
// Link with Radio.cs and AclFlow.cs instead of the physical WinUSB transport.
using System;
using System.Threading;

namespace WS73E
{
    public sealed partial class Dongle
    {
        readonly int drop;
        int platforms, configs, selections, resets, queries;
        bool Bootloader { get { return false; } }
        bool FirmwareRecovered { get; set; }
        bool bsp = true, recover;
        int recoveryAttempts;
        bool TryReopenAfterStall()
        {
            Require(++recoveryAttempts == 1);
            return recover;
        }
        Dongle(int drop) { this.drop = drop; }

        static void Require(bool condition)
        {
            if (!condition) throw new InvalidOperationException("Unexpected configuration sequence");
        }

        void Write(byte[] data)
        {
            if (data.Length == 36)
            {
                if (data[12] == 1 && data[16] == Bsle) selections++;
                if (data[12] == 0) resets++;
            }
            else if (data[65] == Platform) platforms++;
            else
            {
                Require(data[65] == Bsle && data[64] == 0x50 && data.Length == 864);
                configs++;
                Require(configs <= 4 && selections == configs && resets == configs + platforms);
            }
        }

        void Control(byte request)
        {
            Require(request == 31 && (configs == 1 || configs == 3));
            queries++;
        }

        byte[] Read(byte ep, int size)
        {
            Require(ep == 0x83 && size == 8);
            return new byte[] { bsp ? (byte)1 : (byte)0, 0, 0, 0, 0, 0, 0, 0 };
        }

        int ReadInto(byte ep, byte[] frame)
        {
            Require(ep == 0x81);
            if (configs <= drop)
            {
                Thread.Sleep(2250);
                throw new TimeoutException();
            }
            // One HCC slot carrying the BSLE 2/2 acknowledgement.
            Array.Clear(frame, 0, 104);
            frame[0] = 2;
            frame[4] = 104;
            frame[12] = 12;
            frame[93] = Bsle;
            frame[94] = 8;
            frame[96] = 2;
            frame[100] = 2;
            return 104;
        }

        public static void Main()
        {
            for (int lost = 0; lost <= 2; lost++)
            {
                var d = new Dongle(lost);
                try
                {
                    d.Start();
                    d.Start(); // Already ready, no additional traffic.
                    Require(lost < 2 && d.ready);
                }
                catch (TimeoutException ex)
                {
                    Require(lost == 2 && !d.ready && ex.Message.Contains("BSLE 2/2"));
                }
                int retries = lost == 0 ? 0 : 1;
                Require(d.platforms == 1 && d.configs == 1 + retries &&
                    d.ConfigurationRetries == retries && d.queries == retries);
                Require(d.recoveryAttempts == (lost == 2 ? 1 : 0));
                Console.WriteLine("PASS dropped={0} writes={1} ready={2}", lost, d.configs, d.ready);
            }
            var silent = new Dongle(2) { bsp = false, recover = true };
            try { silent.Start(); throw new Exception("Missing BSP accepted"); }
            catch (TimeoutException) { Require(!silent.ready && silent.recoveryAttempts == 0); }
            var restored = new Dongle(2) { recover = true };
            restored.Start();
            Require(restored.ready && restored.FirmwareRecovered && restored.configs == 3);
            var stuck = new Dongle(4) { recover = true };
            try { stuck.Start(); throw new Exception("Persistent failure accepted"); }
            catch (ConfigurationStalledException) { Require(!stuck.ready && stuck.recoveryAttempts == 1); }
            Console.WriteLine("PASS BSP guard, post-reset handshake, bounded recovery");
        }
    }
}
