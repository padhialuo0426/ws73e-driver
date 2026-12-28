// SPDX-License-Identifier: GPL-2.0-only
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32;

[assembly: InternalsVisibleTo("Ws73eHotplug")]

namespace WS73E
{
    public sealed partial class Dongle
    {
        // WS73 SDK hcc_cfg_comm.h. The interrupt notification is a bit mask.
        const byte HeartbeatEnable = 9, HeartbeatDisable = 10, Heartbeat = 28;
        const uint HeartbeatAck = 1u << 27;
        const string Cache = @"SOFTWARE\WS73E\Hotplug";
        const string Installation = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WS73E";
        bool allowRecovery;
        public bool FirmwareRecovered { get; private set; }

        [DllImport("winusb.dll", SetLastError=true)]
        static extern bool WinUsb_GetDescriptor(IntPtr usb, byte type, byte index, ushort language,
            [Out] byte[] data, int size, out int actual);

        bool SupportedRuntime()
        {
            var descriptor = new byte[18];
            int count;
            Check(WinUsb_GetDescriptor(usb, 1, 0, 0, descriptor, descriptor.Length, out count), "USB device descriptor");
            return count == descriptor.Length && Word(descriptor, 8) == 0xffff &&
                Word(descriptor, 10) == 0x3733 && Word(descriptor, 12) == 0x0318;
        }

        // The device watchdog resets the module after acknowledged heartbeats
        // stop. Observe removal before returning to the loader. Never cycle VBUS.
        internal void RestartFirmware(string folder)
        {
            if (ready || Bootloader || !SupportedRuntime())
                throw new InvalidOperationException("Expected an idle WS73E REV_0318 runtime");
            FirmwareImages(folder); // Verify reload material before leaving runtime.
            bool removed = false;
            Control(HeartbeatEnable);
            try
            {
                for (int pulse = 0; pulse < 3; pulse++)
                {
                    Thread.Sleep(900);
                    Control(Heartbeat);
                    byte[] reply = Read(0x83, 8);
                    if (reply.Length != 8 || (BitConverter.ToUInt32(reply, 0) & HeartbeatAck) == 0)
                        throw new IOException("Missing WS73E heartbeat acknowledgement");
                }
                var timer = Stopwatch.StartNew();
                while (timer.ElapsedMilliseconds < 7000)
                {
                    Thread.Sleep(50);
                    if (Array.Exists(Paths(), p => String.Equals(p, devicePath, StringComparison.OrdinalIgnoreCase)))
                        continue;
                    removed = true;
                    Dispose();
                    return;
                }
                throw new TimeoutException("WS73E did not leave runtime after heartbeat timeout");
            }
            finally
            {
                if (!removed) Control(HeartbeatDisable);
            }
        }

        static object ReadCache(string id)
        {
            using (var verified = Registry.LocalMachine.OpenSubKey(Cache))
                return verified == null ? null : verified.GetValue(id);
        }

        // Only Dongle.Open opts into automatic recovery. The hotplug worker
        // uses the raw constructor and must never wait on itself.
        bool TryReopenAfterStall()
        {
            if (!allowRecovery) return false;
            allowRecovery = false;
            string id = devicePath.Substring(4, devicePath.LastIndexOf('#') - 4).Replace('#', '\\');
            using (var installation = Registry.LocalMachine.OpenSubKey(Installation))
            {
                if (installation == null ||
                    !Object.Equals(installation.GetValue("HeartbeatRecovery"), 1)) return false;
                string folder = installation.GetValue("InstallLocation") as string;
                if (folder == null || !File.Exists(Path.Combine(folder, "Ws73eHotplug.exe"))) return false;
                object last = ReadCache("Recovery:" + id);
                if (last is long && DateTime.UtcNow.Ticks - (long)last < TimeSpan.TicksPerMinute) return false;
                object previous = ReadCache(id);
                RestartFirmware(folder);
                var timer = Stopwatch.StartNew();
                while (timer.ElapsedMilliseconds < 20000)
                {
                    Thread.Sleep(150);
                    // The worker updates this stamp only after the new runtime ACK.
                    object current = ReadCache(id);
                    if (!(current is long) || Object.Equals(current, previous)) continue;
                    try { Connect(devicePath); }
                    catch (IOException) { continue; }
                    catch (Win32Exception) { continue; }
                    if (Bootloader) { Dispose(); continue; }
                    pending.Clear();
                    sequence = 0;
                    queue = -1;
                    return true;
                }
                throw new TimeoutException("Waiting for WS73E Hotplug to verify the original USB instance");
            }
        }
    }
}
