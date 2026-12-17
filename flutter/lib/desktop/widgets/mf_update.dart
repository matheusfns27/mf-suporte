// MF Suporte: atualização pedida pelo usuário (botão "Buscar atualizações" no Sobre e pergunta
// ao abrir a janela principal).
//
// A tela só VERIFICA se há versão nova ('mf-update-check', mesmo caminho verificado do serviço).
// Quem baixa e instala é o serviço (SYSTEM), sem UAC: a tela manda por IPC um pedido SEM
// parâmetros ('mf-update-start') e acompanha o estado ('mf-update-status'). Ver
// src/updater/manual.rs.
import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';

const String _kTagChecking = 'mf-update-checking';
const String _kTagAsk = 'mf-update-ask';
const String _kTagProgress = 'mf-update-progress';
const String _kTagResult = 'mf-update-result';

/// Algum fluxo de atualização (busca, pergunta ou instalação) está aberto nesta janela.
bool _mfUpdateBusy = false;

/// A pergunta ao abrir a janela roda uma vez por processo da tela.
bool _mfOpenCheckStarted = false;

/// Só a versão instalada no Windows atualiza pelo serviço.
bool mfUpdateSupported() => isWindows && bind.mainIsInstalled();

Future<Map<String, dynamic>> _mfGetJson(String key) async {
  try {
    final text = await bind.mainGetCommon(key: key);
    final value = jsonDecode(text);
    if (value is Map<String, dynamic>) {
      return value;
    }
  } catch (e) {
    debugPrint('MF Suporte: $key: $e');
  }
  return <String, dynamic>{};
}

/// Botão "Buscar atualizações" da página Sobre.
Future<void> mfCheckUpdateManual() async {
  if (!mfUpdateSupported() || _mfUpdateBusy) {
    return;
  }
  _mfUpdateBusy = true;
  var keepBusy = false;
  try {
    var canceled = false;
    unawaited(gFFI.dialogManager.show<void>(
      (setState, close, context) => CustomAlertDialog(
        title: Text(translate('mf-update-checking')),
        content: const LinearProgressIndicator(),
        actions: [
          dialogButton('Cancel', onPressed: () {
            canceled = true;
            close();
          }, isOutline: true),
        ],
        onCancel: () {
          canceled = true;
          close();
        },
      ),
      tag: _kTagChecking,
    ).catchError((_) {}));
    final result = await _mfGetJson('mf-update-check');
    gFFI.dialogManager.dismissByTag(_kTagChecking);
    if (canceled) {
      return;
    }
    final status = result['status'];
    if (status == 'available' && result['version'] is String) {
      keepBusy = true;
      _mfAskUpdate(result['version'] as String);
    } else if (status == 'latest') {
      final version = (result['version'] ?? result['current'] ?? '').toString();
      _mfShowResult(translate('mf-update-latest-{$version}-tip'));
    } else {
      _mfShowResult(translate('mf-update-check-error-tip'));
    }
  } finally {
    if (!keepBusy) {
      _mfUpdateBusy = false;
    }
  }
}

/// Ao abrir a janela principal: verifica em segundo plano e só pergunta se houver versão nova.
/// "Agora não" não fica gravado: pergunta de novo na próxima vez que a janela for aberta.
void mfCheckUpdateOnOpen() {
  if (_mfOpenCheckStarted || !mfUpdateSupported()) {
    return;
  }
  _mfOpenCheckStarted = true;
  Timer(const Duration(seconds: 5), () async {
    if (_mfUpdateBusy) {
      return;
    }
    final result = await _mfGetJson('mf-update-check');
    if (_mfUpdateBusy) {
      return;
    }
    if (result['status'] == 'available' && result['version'] is String) {
      _mfUpdateBusy = true;
      _mfAskUpdate(result['version'] as String);
    }
  });
}

/// "Nova versão X disponível. Deseja atualizar agora?" [Sim] [Agora não].
/// Clicar fora ou Esc = "Agora não". Espera `_mfUpdateBusy` já ligado.
void _mfAskUpdate(String version) {
  var accepted = false;
  gFFI.dialogManager
      .show<void>(
    (setState, close, context) => CustomAlertDialog(
      title: Text(translate('Status')),
      content: Text(translate('mf-update-available-{$version}-tip')),
      actions: [
        dialogButton('mf-update-not-now', onPressed: close, isOutline: true),
        dialogButton('mf-update-yes', onPressed: () {
          accepted = true;
          close();
        }),
      ],
      onSubmit: () {
        accepted = true;
        close();
      },
      onCancel: close,
    ),
    tag: _kTagAsk,
    clickMaskDismiss: true,
  )
      .then((_) {
    if (accepted) {
      _mfRunUpdate();
    } else {
      _mfUpdateBusy = false;
    }
  }).catchError((_) {
    _mfUpdateBusy = false;
  });
}

void _mfShowResult(String text) {
  gFFI.dialogManager
      .show<void>(
        (setState, close, context) => CustomAlertDialog(
          title: Text(translate('Status')),
          content: Text(text),
          actions: [dialogButton('OK', onPressed: close)],
          onSubmit: close,
          onCancel: close,
        ),
        tag: _kTagResult,
        clickMaskDismiss: true,
      )
      .catchError((_) {});
}

String _mfMegabytes(num bytes) =>
    (bytes / (1024 * 1024)).toStringAsFixed(1).replaceAll('.', ',');

/// Pede a atualização ao serviço e mostra o progresso até o instalador fechar o programa.
/// Espera `_mfUpdateBusy` já ligado.
Future<void> _mfRunUpdate() async {
  // Quantas consultas seguidas sem resposta do serviço antes de desistir (fora da instalação).
  const maxUnreachable = 5;
  // Depois de "Instalando", o serviço e esta janela são encerrados pelo instalador e a janela
  // abre de novo sozinha. Se nada disso acontecer neste tempo, algo falhou.
  const installingTimeout = Duration(minutes: 3);
  // Teto geral, para o diálogo modal nunca ficar preso.
  const overallTimeout = Duration(minutes: 20);

  String step = translate('mf-update-step-checking');
  StateSetter? setDialogState;
  // "Fechar" (ou clicar fora / Esc) só fecha o diálogo: o serviço continua a atualização.
  var finished = false;
  var closedByUser = false;
  gFFI.dialogManager
      .show<void>(
        (setState, close, context) {
          setDialogState = setState;
          return CustomAlertDialog(
            title: Text(translate('mf-update-updating')),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(translate('mf-update-updating-tip')),
                const SizedBox(height: 16),
                const LinearProgressIndicator(),
                const SizedBox(height: 8),
                Text(step, style: Theme.of(context).textTheme.bodySmall),
                const SizedBox(height: 8),
                Text(translate('mf-update-background-tip'),
                    style: Theme.of(context).textTheme.bodySmall),
              ],
            ),
            actions: [
              dialogButton('Close', onPressed: close, isOutline: true),
            ],
            onCancel: close,
          );
        },
        tag: _kTagProgress,
        clickMaskDismiss: true,
      )
      .then((_) {
        if (!finished) {
          closedByUser = true;
        }
      })
      .catchError((_) {});

  void setStep(String text) {
    if (text == step) return;
    step = text;
    try {
      setDialogState?.call(() {});
    } catch (_) {}
  }

  void finish(String? message) {
    finished = true;
    gFFI.dialogManager.dismissByTag(_kTagProgress);
    _mfUpdateBusy = false;
    if (message != null) {
      _mfShowResult(message);
    }
  }

  final started = DateTime.now();
  DateTime? installingSince;
  // O serviço já respondeu "verificando/baixando/instalando" a este pedido.
  var serviceAnswered = false;
  var unreachable = 0;
  var idleCount = 0;
  var request = 'mf-update-start';

  while (true) {
    if (closedByUser) {
      // O usuário fechou o diálogo: para de acompanhar; o serviço segue sozinho.
      _mfUpdateBusy = false;
      return;
    }
    final result = await _mfGetJson(request);
    if (closedByUser) {
      _mfUpdateBusy = false;
      return;
    }
    request = 'mf-update-status';
    final state = result['state'];
    if (state == 'checking') {
      unreachable = 0;
      serviceAnswered = true;
      setStep(translate('mf-update-step-checking'));
    } else if (state == 'downloading') {
      unreachable = 0;
      serviceAnswered = true;
      final detail = result['detail'];
      if (detail is Map && detail['total'] is num && detail['total'] > 0) {
        final downloaded = detail['downloaded'] is num ? detail['downloaded'] : 0;
        setStep(translate(
            'mf-update-step-downloading-{${_mfMegabytes(downloaded)} / ${_mfMegabytes(detail['total'])} MB}'));
      } else {
        setStep(translate('mf-update-step-downloading-{…}'));
      }
    } else if (state == 'installing') {
      unreachable = 0;
      serviceAnswered = true;
      installingSince ??= DateTime.now();
      setStep(translate('mf-update-step-installing'));
    } else if (state == 'up-to-date') {
      // O serviço refez a verificação e não achou versão mais nova (ex.: release retirada).
      final version = await bind.mainGetVersion();
      finish(translate('mf-update-latest-{$version}-tip'));
      return;
    } else if (state == 'failed') {
      finish(translate('mf-update-failed-tip'));
      return;
    } else if (state == 'idle') {
      // Serviço reiniciado sem ter instalado (ou respondeu antes de começar).
      idleCount++;
      if (installingSince == null && idleCount >= 3) {
        finish(translate('mf-update-failed-tip'));
        return;
      }
    } else {
      // Sem resposta do serviço. Se ele já tinha aceitado o pedido, é o esperado: o instalador
      // pode derrubá-lo a qualquer momento depois do download. Trata como instalação (limite de
      // 3 min) em vez de mostrar erro.
      if (serviceAnswered) {
        installingSince ??= DateTime.now();
        setStep(translate('mf-update-step-installing'));
      } else {
        unreachable++;
        if (unreachable >= maxUnreachable) {
          finish(translate('mf-update-failed-tip'));
          return;
        }
      }
    }
    final now = DateTime.now();
    if ((installingSince != null &&
            now.difference(installingSince) > installingTimeout) ||
        now.difference(started) > overallTimeout) {
      finish(translate('mf-update-failed-tip'));
      return;
    }
    await Future.delayed(const Duration(seconds: 1));
  }
}
