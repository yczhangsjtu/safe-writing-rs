import 'dart:math';
import 'package:flutter_test/flutter_test.dart';
import 'package:safe_writing_mobile/ui/app_pin_dialogs.dart';

void main() {
  test('shuffledPinDigits returns permutation 0..9 and varies order across calls', () {
    final rng = Random(42);
    final first = shuffledPinDigits(rng);
    expect(List<int>.of(first)..sort(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    var anyDifferent = false;
    for (var i = 0; i < 10; i++) {
      final next = shuffledPinDigits(rng);
      expect(List<int>.of(next)..sort(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
      if (next.join(',') != first.join(',')) anyDifferent = true;
    }
    expect(anyDifferent, isTrue);
  });
}
