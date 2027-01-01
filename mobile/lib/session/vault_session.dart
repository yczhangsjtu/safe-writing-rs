import 'dart:async';

import 'package:flutter/foundation.dart';

import '../core/document_codec.dart';
import '../core/file_store.dart';

/// Holds an unlocked decrypted document in memory, auto-saves changes into
/// encrypted `.safe` form, and can lock/wipe synchronously on screen-off.
class VaultSession extends ChangeNotifier {
  final String bareName;
  final FileStore fileStore;
  String _password;
  SafeDocument doc;

  bool _locked = false;
  bool _readOnly = false;
  int _editRevision = 0;
  int _savedRevision = 0;
  bool _saving = false;
  String? lastSaveError;
  DateTime? lastSavedAt;
  Timer? _debounce;
  Future<void> _saveChain = Future.value();

  VaultSession({
    required this.bareName,
    required this.fileStore,
    required String password,
    required this.doc,
  }) : _password = password; // ignore: prefer_initializing_formals

  bool get isChat => doc.mode == DocMode.chat;
  bool get isLocked => _locked;
  bool get isReadOnly => _readOnly;
  bool get isSaving => _saving;
  bool get hasUnsavedChanges => !_locked && _editRevision != _savedRevision;

  void _assertWritable() {
    if (_locked) throw StateError('Session is locked');
    if (_readOnly) throw StateError('Session is read-only');
  }

  /// Wipes password from session memory immediately and forbids any future save/re-encryption.
  void enterReadOnlyAndClearPassword() {
    if (_locked) return;
    _debounce?.cancel();
    _readOnly = true;
    _password = '';
    notifyListeners();
  }

  void updatePassageContent(int index, String content) {
    _assertWritable();
    if (index < 0 || index >= doc.passages.length) return;
    if (doc.passages[index].content == content) return;
    doc.passages[index].content = content;
    _markEdited(immediate: false);
  }

  void updatePassageTitle(int index, String title) {
    _assertWritable();
    if (index < 0 || index >= doc.passages.length) return;
    if (title.trim().isEmpty || doc.passages[index].title == title) return;
    doc.passages[index].title = title.trim();
    _markEdited(immediate: false);
  }

  int addPassage(String title) {
    _assertWritable();
    final clean = title.trim().isEmpty ? timestampPassageTitle() : title.trim();
    doc.passages.add(PassageData(id: doc.nextId, title: clean, content: ''));
    final idx = doc.passages.length - 1;
    doc.nextId++;
    _markEdited(immediate: true);
    return idx;
  }

  /// Reorders passages; newIndex follows Flutter's adjusted onReorderItem convention.
  void reorderPassages(int oldIndex, int newIndex) {
    _assertWritable();
    final len = doc.passages.length;
    if (oldIndex < 0 || oldIndex >= len) return;
    final clampedNew = newIndex.clamp(0, len - 1);
    if (oldIndex == clampedNew) return;
    final item = doc.passages.removeAt(oldIndex);
    doc.passages.insert(clampedNew, item);
    _markEdited(immediate: true);
  }

  void removePassage(int index) {
    _assertWritable();
    if (index < 0 || index >= doc.passages.length) return;
    doc.passages.removeAt(index);
    _markEdited(immediate: true);
  }

  Future<ChatMsgData> addChatMessage(String text) async {
    _assertWritable();
    if (doc.mode != DocMode.chat) throw StateError('Not a chat file');
    if (text.trim().isEmpty) throw ArgumentError('Empty message');
    final msg = ChatMsgData(
      id: doc.nextId,
      timestamp: DateTime.now().millisecondsSinceEpoch ~/ 1000,
      content: text,
    );
    doc.nextId++;
    doc.messages.add(msg);
    _markEdited(immediate: true);
    return msg;
  }

  Future<void> updateChatMessage(int id, String newContent) async {
    _assertWritable();
    if (newContent.trim().isEmpty) throw ArgumentError('Empty message');
    for (final m in doc.messages) {
      if (m.id == id) {
        m.content = newContent;
        _markEdited(immediate: true);
        return;
      }
    }
    throw ArgumentError('Message $id not found');
  }

  Future<void> deleteChatMessage(int id) async {
    _assertWritable();
    doc.messages.removeWhere((m) => m.id == id);
    _markEdited(immediate: true);
  }

  void _markEdited({required bool immediate}) {
    if (_locked || _readOnly) return;
    _editRevision++;
    lastSaveError = null;
    _debounce?.cancel();
    notifyListeners();
    if (immediate) {
      _enqueueSave();
    } else {
      _debounce = Timer(const Duration(milliseconds: 600), _enqueueSave);
    }
  }

  void _enqueueSave() {
    if (_locked || _readOnly || _editRevision == _savedRevision) return;
    final snapshotCipher = encryptSafeDocument(doc, _password);
    final revisionSnapshot = _editRevision;
    _saveChain = _saveChain.then((_) async {
      _saving = true;
      notifyListeners();
      try {
        await fileStore.writeEncrypted(bareName, snapshotCipher);
        if (revisionSnapshot > _savedRevision) {
          _savedRevision = revisionSnapshot;
        }
        lastSavedAt = DateTime.now();
        lastSaveError = null;
      } catch (e) {
        lastSaveError = e.toString();
      } finally {
        _saving = false;
        if (!_locked) notifyListeners();
      }
    }).catchError((_) {});
  }

  Future<void> saveNow() async {
    if (_locked || _readOnly) return;
    _debounce?.cancel();
    if (_editRevision != _savedRevision) {
      _enqueueSave();
    }
    await _saveChain;
  }

  /// Synchronously snapshots encrypted content, marks locked, wipes plaintext
  /// and password from memory, and chains disk persistence after any in-flight save.
  Future<void> lockAndSave() async {
    if (_locked) return;
    _debounce?.cancel();
    if (_readOnly) {
      _locked = true;
      _password = '';
      doc.passages.clear();
      doc.messages.clear();
      doc.images.clear();
      notifyListeners();
      return;
    }
    final snapshotCipher = encryptSafeDocument(doc, _password);
    _locked = true;

    final future = _saveChain.then((_) async {
      try {
        await fileStore.writeEncrypted(bareName, snapshotCipher);
      } catch (e) {
        lastSaveError = e.toString();
      }
    });
    _saveChain = future;

    _password = '';
    doc.passages.clear();
    doc.messages.clear();
    doc.images.clear();
    notifyListeners();
    return future;
  }

  @override
  void dispose() {
    _debounce?.cancel();
    super.dispose();
  }
}
