import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/agent_avatar.dart';

void main() {
  test('agent faces match the shared vectors', () {
    final file = File('../../shared/src/presentation/agent_face/vectors.json');
    final vectors = jsonDecode(file.readAsStringSync())['vectors'] as List;
    for (final vector in vectors) {
      final name = vector['name'] as String;
      expect(agentHueIndex(name), vector['hueIndex'], reason: name);
      expect(agentInitial(name), vector['initial'], reason: name);
    }
  });
}
