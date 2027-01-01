import 'package:flutter/material.dart'; // ignore: deprecated_member_use

import '../app_controller.dart';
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
  SyncPeer? _selectedPeer;
  bool _savingSettings = false;

  @override
  void initState() {
    super.initState();
    _portCtrl = TextEditingController(text: '$defaultSyncPort');
    _nameCtrl = TextEditingController();
    widget.app.settings.getSyncPort().then((p) {
      if (mounted) _portCtrl.text = '$p';
    });
    widget.app.settings.getSyncName().then((n) {
      if (mounted) _nameCtrl.text = n ?? widget.app.sync?.deviceName ?? '';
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
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('端口需为 1024–65535 之间的整数')),
      );
      return;
    }
    if (name.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('设备名称不能为空')),
      );
      return;
    }
    setState(() => _savingSettings = true);
    try {
      await widget.app.applySyncSettings(port: p, name: name);
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('同步设置已保存并生效')),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('应用同步设置失败: $e')),
        );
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
            tooltip: '立即广播一次',
            icon: const Icon(Icons.wifi_find_outlined),
            onPressed: () {
              app.sync?.sendBeacon();
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('已发送局域网发现广播')),
              );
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
                      Text('同步设置',
                          style: Theme.of(context).textTheme.titleSmall),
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
                          const SizedBox(width: 12),
                          Expanded(
                            flex: 5,
                            child: TextField(
                              key: const Key('sync-name-field'),
                              controller: _nameCtrl,
                              decoration: const InputDecoration(
                                labelText: '本机名称',
                                border: OutlineInputBorder(),
                                isDense: true,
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
                              engine != null && app.syncRunning
                                  ? '运行中 · TCP/UDP 端口 ${engine.boundTcpPort}'
                                  : '同步未运行',
                              style: TextStyle(
                                fontSize: 12,
                                color: app.syncRunning ? Colors.teal : Colors.orange,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 8),
              Text('自动发现的附近设备', style: Theme.of(context).textTheme.titleSmall),
              const SizedBox(height: 6),
              if (engine == null)
                const Text('同步引擎未启动')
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
                          style: TextStyle(color: Colors.grey, height: 1.6),
                        ),
                      );
                    }
                    return Column(
                      children: [
                        for (final peer in peers)
                          ListTile(
                            selected: _selectedPeer?.key == peer.key,
                            leading: Icon(
                              _selectedPeer?.key == peer.key
                                  ? Icons.radio_button_checked
                                  : Icons.radio_button_off,
                              size: 20,
                            ),
                            onTap: () => setState(() => _selectedPeer = peer),
                            title: Text(peer.name),
                            subtitle: Text('${peer.ip}:${peer.port}'),
                          ),
                      ],
                    );
                  },
                ),
              const SizedBox(height: 16),
              Text('发送文件', style: Theme.of(context).textTheme.titleSmall),
              const SizedBox(height: 6),
              if (_selectedPeer == null)
                const SizedBox.shrink()
              else
                for (final f in app.files)
                  Card(
                    child: ListTile(
                      leading: const Icon(Icons.lock_outline, size: 20),
                      title: Text(f),
                      trailing: FilledButton.tonalIcon(
                        icon: const Icon(Icons.send, size: 16),
                        label: const Text('发送'),
                        onPressed: () async {
                          final err =
                              await app.sendCurrentFileToPeer(_selectedPeer!, f);
                          if (!context.mounted) return;
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(
                              content: Text(err == null
                                  ? '已发送《$f》'
                                  : '发送失败: $err'),
                            ),
                          );
                        },
                      ),
                    ),
                  ),
            ],
          );
        },
      ),
    );
  }
}
