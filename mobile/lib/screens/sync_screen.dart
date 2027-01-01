import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../app_controller.dart';
import '../core/device_nickname.dart';
import '../core/settings_store.dart';
import '../core/sync_engine.dart';

class SyncScreen extends StatefulWidget {
  final AppController app;

  const SyncScreen({super.key, required this.app});

  @override
  State<SyncScreen> createState() => _SyncScreenState();
}

class _SyncScreenState extends State<SyncScreen> {
  late final TextEditingController _portCtrl;
  late final TextEditingController _nameCtrl;
  bool _savingSettings = false;

  @override
  void initState() {
    super.initState();
    _portCtrl = TextEditingController(text: '$defaultSyncPort');
    _nameCtrl = TextEditingController();
    widget.app.settings.getSyncPort().then((p) {
      if (mounted) _portCtrl.text = '$p';
    });
    widget.app.settings.getOrCreateSyncName().then((n) {
      if (mounted) _nameCtrl.text = n;
    });
  }

  @override
  void dispose() {
    _portCtrl.dispose();
    _nameCtrl.dispose();
    super.dispose();
  }

  Future<void> _saveSettings() async {
    final p = int.tryParse(_portCtrl.text.trim());
    final name = _nameCtrl.text.trim();
    if (p == null || p < 1024 || p > 65535) {
      ScaffoldMessenger.of(context)
          .showSnackBar(const SnackBar(content: Text('端口需为 1024–65535 之间的整数')));
      return;
    }
    if (name.isEmpty) {
      ScaffoldMessenger.of(context)
          .showSnackBar(const SnackBar(content: Text('设备名称不能为空')));
      return;
    }
    setState(() => _savingSettings = true);
    try {
      await widget.app.applySyncSettings(port: p, name: name);
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('同步设置已保存')));
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('应用同步设置失败: $e')));
      }
    } finally {
      if (mounted) setState(() => _savingSettings = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final app = widget.app;
    return Scaffold(
      appBar: AppBar(
        title: const Text('局域网文件同步'),
        actions: [
          IconButton(
            tooltip: '重新搜索设备',
            icon: const Icon(Icons.wifi_find_outlined),
            onPressed: () {
              app.sync?.sendBeacon();
              ScaffoldMessenger.of(context)
                  .showSnackBar(const SnackBar(content: Text('已广播')));
            },
          ),
        ],
      ),
      body: ListenableBuilder(
        listenable: app,
        builder: (context, _) {
          final engine = app.sync;
          return ListView(
            padding: const EdgeInsets.all(12),
            children: [
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        '同步设置',
                        style: Theme.of(context).textTheme.titleSmall,
                      ),
                      const SizedBox(height: 10),
                      Row(
                        children: [
                          Expanded(
                            flex: 2,
                            child: TextField(
                              key: const Key('sync-port-field'),
                              controller: _portCtrl,
                              keyboardType: TextInputType.number,
                              decoration: const InputDecoration(
                                labelText: '端口',
                                border: OutlineInputBorder(),
                                isDense: true,
                              ),
                            ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            flex: 5,
                            child: TextField(
                              key: const Key('sync-name-field'),
                              controller: _nameCtrl,
                              decoration: InputDecoration(
                                labelText: '本机名称',
                                border: const OutlineInputBorder(),
                                isDense: true,
                                suffixIcon: IconButton(
                                  key: const Key('sync-name-shuffle-btn'),
                                  tooltip: '随机换一个名称',
                                  icon: const Icon(
                                    Icons.casino_outlined,
                                    size: 20,
                                  ),
                                  onPressed: () {
                                    setState(() {
                                      _nameCtrl.text = randomDeviceNickname();
                                    });
                                  },
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      Row(
                        children: [
                          FilledButton.icon(
                            key: const Key('sync-save-settings-btn'),
                            onPressed: _savingSettings ? null : _saveSettings,
                            icon: const Icon(Icons.save_outlined, size: 18),
                            label: const Text('保存设置'),
                          ),
                          const SizedBox(width: 12),
                          Expanded(
                            child: Text(
                              app.syncRunning ? '已开启' : '未运行',
                              style: TextStyle(
                                fontSize: 12,
                                color: app.syncRunning
                                    ? Colors.teal
                                    : Colors.orange,
                              ),
                            ),
                          ),
                        ],
                      ),
                      SwitchListTile(
                        key: const Key('confirm-receive-switch'),
                        contentPadding: EdgeInsets.zero,
                        title: const Text('收到文件时需确认'),
                        value: app.confirmReceive,
                        onChanged: (v) => app.setConfirmReceiveFiles(v),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 10),
              Text('附近设备', style: Theme.of(context).textTheme.titleSmall),
              const SizedBox(height: 6),
              if (engine == null)
                const Text('同步未启动')
              else
                StreamBuilder<List<SyncPeer>>(
                  stream: engine.peersStream,
                  initialData: engine.currentPeers,
                  builder: (context, snap) {
                    final peers = snap.data ?? const <SyncPeer>[];
                    if (peers.isEmpty) {
                      return const Padding(
                        padding: EdgeInsets.all(16),
                        child: Text(
                          '正在搜索附近设备…',
                          style: TextStyle(color: Colors.grey),
                        ),
                      );
                    }
                    return Column(
                      children: [
                        for (final peer in peers)
                          Card(
                            margin: const EdgeInsets.symmetric(vertical: 3),
                            child: ListTile(
                              dense: true,
                              leading: const Icon(
                                Icons.devices_outlined,
                                size: 22,
                              ),
                              title: Text(peer.name),
                              subtitle: Text('${peer.ip}:${peer.port}'),
                            ),
                          ),
                      ],
                    );
                  },
                ),
            ],
          );
        },
      ),
    );
  }
}
