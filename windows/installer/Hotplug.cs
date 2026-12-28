// SPDX-License-Identifier: GPL-2.0-only
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Microsoft.Win32;

namespace WS73E
{
    // Short-lived task. No device names or paths are taken from the event.
    static class Hotplug
    {
        const string Device = @"USB\VID_FFFF&PID_3733";
        const string Interface = @"USB\Class_E0&SubClass_02&Prot_02";
        const int PresentEnumerator = 0x100 | 1;
        const int BufferSmall = 0x1a, NoSuchValue = 0x25;
        const int HardwareIds = 2, CompatibleIds = 3, Service = 5;
        const int FailedInstall = 28;
        const int BootDiscoveryMs = 12000;

        [StructLayout(LayoutKind.Sequential)]
        struct PropertyKey { public Guid Format; public uint Id; }

        [DllImport("cfgmgr32.dll")]
        static extern int CM_Get_DevNode_PropertyW(uint node, ref PropertyKey key, out uint type,
            out long value, ref int bytes, int flags);

        // DEVPKEY_Device_LastArrivalDate distinguishes successive enumerations
        // of the same instance. A missing timestamp must never suppress a test.
        static long Arrival(uint node)
        {
            var key = new PropertyKey { Format = new Guid("83da6326-97a6-4088-9453-a1923f573b29"), Id = 102 };
            int size = 8;
            uint type;
            long value;
            return CM_Get_DevNode_PropertyW(node, ref key, out type, out value, ref size, 0) == 0 &&
                type == 0x10 && size == 8 ? value : 0;
        }

        [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
        static extern int CM_Get_Device_ID_List_SizeW(out int size, string filter, int flags);
        [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
        static extern int CM_Get_Device_ID_ListW(string filter, [Out] char[] ids, int size, int flags);
        [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
        static extern int CM_Locate_DevNodeW(out uint node, string id, int flags);
        [DllImport("cfgmgr32.dll")]
        static extern int CM_Get_DevNode_Status(out uint status, out int problem, uint node, int flags);
        [DllImport("cfgmgr32.dll")]
        static extern int CM_Get_DevNode_Registry_PropertyW(uint node, int key, out int type,
            [Out] byte[] data, ref int bytes, int flags);

        static string[] Present()
        {
            for (int i = 0; i < 5; i++)
            {
                int size;
                int result = CM_Get_Device_ID_List_SizeW(out size, Device, PresentEnumerator);
                if (result != 0) throw new IOException("USB device list size: " + result);
                var data = new char[size];
                result = CM_Get_Device_ID_ListW(Device, data, size, PresentEnumerator);
                if (result == BufferSmall) continue;
                if (result != 0) throw new IOException("USB device list: " + result);
                return new string(data).Split(new char[] { '\0' }, StringSplitOptions.RemoveEmptyEntries);
            }
            throw new IOException("USB device list did not stabilize");
        }

        static string[] Property(uint node, int key)
        {
            byte[] data = new byte[4096];
            int size = data.Length, type;
            int result = CM_Get_DevNode_Registry_PropertyW(node, key, out type, data, ref size, 0);
            if (result == NoSuchValue) return new string[0];
            if (result != 0 || type != (key == Service ? 1 : 7)) throw new IOException("USB property " + key + ": " + result);
            return Encoding.Unicode.GetString(data, 0, size).Split(new char[] { '\0' }, StringSplitOptions.RemoveEmptyEntries);
        }

        static bool Has(string[] values, string target)
        {
            return Array.Exists(values, s => String.Equals(s, target, StringComparison.OrdinalIgnoreCase));
        }

        static readonly Stopwatch Clock = Stopwatch.StartNew();
        static void Log(string text) { Console.WriteLine("{0} ms: {1}", Clock.ElapsedMilliseconds, text); }

        static bool ProcessDevice(string id, bool checkOnly, HashSet<string> sent, RegistryKey verified,
                                  HashSet<string> restarting)
        {
            if (!id.StartsWith(Device + @"\", StringComparison.OrdinalIgnoreCase)) return false;
            uint node, status;
            int problem;
            if (CM_Locate_DevNodeW(out node, id, 0) != 0 ||
                CM_Get_DevNode_Status(out status, out problem, node, 0) != 0) return true;
            string[] hw = Property(node, HardwareIds);
            bool rom = Has(hw, Device + "&REV_0100");
            if ((!rom && !Has(hw, Device + "&REV_0318")) || !Has(Property(node, CompatibleIds), Interface)) return false;
            string[] service = Property(node, Service);
            if (checkOnly)
            {
                Log((rom ? "ROM " : "runtime ") + String.Join(",", service) + " problem=" + problem);
                return false;
            }
            if (problem == FailedInstall && service.Length == 0)
            {
                Bind.Install(id);
                Log(rom ? "Bound ROM" : "Bound runtime");
                return true;
            }
            if (service.Length != 0 && !Has(service, "WinUSB")) return false;
            if (problem != 0 || service.Length == 0) return true;
            if (rom && sent.Contains(id)) return true;
            long arrival = rom ? 0 : Arrival(node);
            bool refresh = restarting != null && !sent.Contains(id);
            if (!refresh && arrival != 0 && Object.Equals(verified.GetValue(id), arrival)) return false;
            string prefix = @"\\?\" + id.Replace('\\', '#') + "#";
            foreach (string path in Dongle.Paths())
            {
                if (!path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) continue;
                Dongle dongle;
                try { dongle = new Dongle(path); }
                catch (IOException) { return true; }
                catch (Win32Exception ex)
                {
                    // Leave exclusive application sessions alone.
                    if (ex.NativeErrorCode == 32 || ex.NativeErrorCode == 5) throw;
                    return true;
                }
                using (dongle)
                {
                    if (dongle.Bootloader != rom) return true;
                    // Both images report REV_0318. During an explicit install,
                    // return each running stick to ROM once, even if it was healthy.
                    if (refresh && !rom)
                    {
                        if (restarting.Add(id))
                        {
                            dongle.RestartFirmware(AppDomain.CurrentDomain.BaseDirectory);
                            Log("Waiting for installation ROM: " + id);
                        }
                        return true;
                    }
                    if (!rom)
                    {
                        // Require the BSLE configuration ACK before marking this
                        // arrival healthy. No application traffic is replayed.
                        try { dongle.Start(); }
                        catch (ConfigurationStalledException)
                        {
                            // Never reset freshly uploaded firmware or repeat a reset
                            // from one of the PnP events that the reset generated.
                            string key = "Recovery:" + id;
                            long last = (long)verified.GetValue(key, 0L);
                            long now = DateTime.UtcNow.Ticks;
                            if (sent.Contains(id) || now - last < TimeSpan.TicksPerMinute) throw;
                            verified.SetValue(key, now, RegistryValueKind.QWord);
                            dongle.RestartFirmware(AppDomain.CurrentDomain.BaseDirectory);
                            Log("Stalled firmware left runtime");
                            return true;
                        }
                        if (arrival == 0 || Arrival(node) != arrival) return true;
                        if (sent.Contains(id))
                            verified.SetValue("Firmware:" + id, Dongle.FirmwareSha256);
                        verified.SetValue(id, arrival, RegistryValueKind.QWord);
                        Log("Runtime handshake OK");
                        return false;
                    }
                    verified.DeleteValue(id, false);
                    verified.DeleteValue("Firmware:" + id, false);
                    dongle.StartFirmware(AppDomain.CurrentDomain.BaseDirectory);
                    verified.SetValue("Recovery:" + id, DateTime.UtcNow.Ticks, RegistryValueKind.QWord);
                    sent.Add(id);
                    Log("Uploaded firmware");
                }
                break;
            }
            return true;
        }

        static int Run(bool check, RegistryKey verified, bool install = false)
        {
            // Task Scheduler can start before the USB hubs. Already bound
            // devices may not generate a null-driver event when they arrive.
            bool discover = !check && !install && verified.GetValue("BootScanComplete") == null;
            var restarting = install ? new HashSet<string>(StringComparer.OrdinalIgnoreCase) : null;
            var sent = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var pending = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var failed = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            do
            {
                foreach (string id in Present())
                {
                    if (failed.Contains(id)) continue;
                    try
                    {
                        if (ProcessDevice(id, check, sent, verified, restarting)) pending.Add(id);
                        else pending.Remove(id);
                    }
                    catch (Exception ex)
                    {
                        // A failed controller must not stop enumeration of its peers.
                        Console.Error.WriteLine(ex.Message);
                        failed.Add(id);
                        pending.Remove(id);
                    }
                }
                if (check) return failed.Count == 0 && pending.Count == 0 ? 0 : 1;
                if (pending.Count == 0 && (!discover || Clock.ElapsedMilliseconds >= BootDiscoveryMs))
                {
                    if (discover) verified.SetValue("BootScanComplete", 1, RegistryValueKind.DWord);
                    return failed.Count == 0 ? 0 : 1;
                }
                Thread.Sleep(pending.Count == 0 ? 250 : 60);
            } while (Clock.ElapsedMilliseconds < 45000);
            throw new TimeoutException("WS73E did not finish re-enumeration");
        }

        static int Main(string[] args)
        {
            try
            {
                bool install = args.Length == 1 && args[0] == "--install";
                if (install || (args.Length == 1 && args[0] == "--check"))
                {
                    Dongle.FirmwareImages(AppDomain.CurrentDomain.BaseDirectory);
                    if (!install) return Run(true, null);
                }
                else if (args.Length != 0) return 2;
                // Cache only successful arrivals for this boot. Queued PnP events
                // must not reopen a controller that has already been verified.
                using (var cache = Registry.LocalMachine.CreateSubKey(@"SOFTWARE\WS73E\Hotplug",
                    RegistryKeyPermissionCheck.ReadWriteSubTree, RegistryOptions.Volatile))
                    return Run(false, cache, install);
            }
            catch (Exception ex) { Console.Error.WriteLine(ex.Message); return 1; }
        }
    }
}
