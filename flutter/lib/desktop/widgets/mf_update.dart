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
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/utils/multi_window_manager.dart';

const String _kTagChecking = 'mf-update-checking';
const String _kTagAsk = 'mf-update-ask';
const String _kTagService = 'mf-update-service';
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
  // Serviço parado: avisa antes de buscar na rede (sem ele não há quem instale).
  if (_mfServiceStopped()) {
    _mfAskStartService();
    return;
  }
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

// Opções do cartão "Atualizações" (Configurações -> Geral). O serviço lê as mesmas chaves
// (src/updater/schedule.rs); aqui só se leem e gravam pelo caminho normal das opções.
const String kMfUpdOnBoot = 'mf-update-on-boot';
const String kMfUpdOnOpen = 'mf-update-on-open';
const String kMfUpdDaily = 'mf-update-daily';
const String kMfUpdDailyTime = 'mf-update-daily-time';
const String kMfUpdWeekly = 'mf-update-weekly';
const String kMfUpdWeeklyDay = 'mf-update-weekly-day';
const String kMfUpdWeeklyTime = 'mf-update-weekly-time';
const String kMfUpdMode = 'mf-update-mode';
const String kMfUpdAvailable = 'mf-update-available';

/// "Y" liga, "N" desliga; vazio ou outro valor = padrão.
bool mfUpdateFlag(String key, bool defaultValue) {
  final v = bind.mainGetOptionSync(key: key);
  if (v == 'Y') return true;
  if (v == 'N') return false;
  return defaultValue;
}

/// Padrão de fábrica: ao iniciar e ao abrir ligados; diário e semanal desligados.
bool mfUpdateOnBoot() => mfUpdateFlag(kMfUpdOnBoot, true);
bool mfUpdateDaily() => mfUpdateFlag(kMfUpdDaily, false);
bool mfUpdateWeekly() => mfUpdateFlag(kMfUpdWeekly, false);

/// "Ao abrir o aplicativo" vale como ligado se tudo estiver desligado (igual ao serviço).
bool mfUpdateOnOpen() =>
    mfUpdateFlag(kMfUpdOnOpen, true) ||
    !(mfUpdateOnBoot() || mfUpdateDaily() || mfUpdateWeekly());

/// Modo padrão: atualizar em silêncio. Só "notify" mostra aviso.
bool mfUpdateNotifyMode() => bind.mainGetOptionSync(key: kMfUpdMode) == 'notify';

/// Versão para a qual o usuário já disse "Agora não" nesta execução da tela.
String _mfDismissedVersion = '';

/// Valor de `mf-update-available` no momento do "Agora não" (o vigia não consulta enquanto
/// ele não mudar).
String _mfDismissedAvailable = '';

/// Voltas do vigia sem consultar a rede depois de uma consulta que não gerou pergunta.
int _mfWatcherSkip = 0;

/// Modo aviso: a pergunta ficou para depois porque havia sessão remota ativa; o vigia pergunta
/// ao serviço a cada minuto (sem rede) e faz a checagem quando a sessão acabar.
bool _mfAskAfterSession = false;

/// O serviço diz que há sessão remota ativa? Sem resposta do serviço = não (sem serviço não há
/// instalação, e a tela segue como antes).
Future<bool> _mfSessionActive() async {
  try {
    return await bind.mainGetCommon(key: 'mf-update-conns') == 'true';
  } catch (_) {
    return false;
  }
}

/// Ao abrir a janela principal: verifica em segundo plano (se "Ao abrir o aplicativo" estiver
/// ligado) e, a cada minuto, vigia o aviso gravado pelo serviço (modo "mostrar aviso").
/// Versão nova: modo aviso pergunta; modo silencioso manda o serviço instalar sem perguntar.
/// "Agora não" não fica gravado: pergunta de novo na próxima vez que a janela for aberta.
void mfCheckUpdateOnOpen() {
  if (_mfOpenCheckStarted || !mfUpdateSupported()) {
    return;
  }
  _mfOpenCheckStarted = true;
  Timer(const Duration(seconds: 5), () async {
    if (mfUpdateOnOpen() ||
        (mfUpdateNotifyMode() &&
            bind.mainGetOptionSync(key: kMfUpdAvailable).isNotEmpty)) {
      await _mfAutoCheck();
    }
  });
  Timer.periodic(const Duration(minutes: 1), (_) async {
    if (_mfWatcherSkip > 0) {
      _mfWatcherSkip--;
      return;
    }
    final pending = bind.mainGetOptionSync(key: kMfUpdAvailable);
    // Já dispensado ("Agora não") com este mesmo aviso: não consulta o GitHub de novo até o
    // serviço gravar outro valor.
    if (mfUpdateNotifyMode() &&
        (_mfAskAfterSession ||
            (pending.isNotEmpty && pending != _mfDismissedAvailable))) {
      await _mfAutoCheck(fromWatcher: true);
    }
  });
}

Future<void> _mfAutoCheck({bool fromWatcher = false}) async {
  if (_mfUpdateBusy) {
    return;
  }
  // Modo aviso: nunca pergunta durante uma sessão remota ("Sim" fecharia a sessão). Espera ela
  // acabar, sem consultar o GitHub enquanto isso.
  if (mfUpdateNotifyMode()) {
    if (await _mfSessionActive()) {
      _mfAskAfterSession = true;
      return;
    }
    _mfAskAfterSession = false;
  }
  final result = await _mfGetJson('mf-update-check');
  if (_mfUpdateBusy) {
    return;
  }
  final available =
      result['status'] == 'available' && result['version'] is String;
  if (available) {
    final version = result['version'] as String;
    if (mfUpdateNotifyMode()) {
      if (_mfDismissedVersion == version) {
        if (fromWatcher) {
          _mfWatcherSkip = 30;
        }
        return;
      }
      _mfUpdateBusy = true;
      _mfAskUpdate(version, auto: true);
      return;
    }
    if (!fromWatcher) {
      // Modo silencioso: sem pergunta. O serviço baixa e instala sozinho; o programa fecha e
      // abre de novo ao terminar (mesmo caminho do botão do Sobre, sem a janela de andamento).
      // 'mf-update-auto-start' (não 'mf-update-start'): o serviço checa como a automática e
      // NÃO instala com conexão ativa; nesse caso tenta de novo em 30 min.
      await _mfGetJson('mf-update-auto-start');
    }
    return;
  }
  // Nada a perguntar: não consulta a rede de novo a cada minuto por causa do mesmo aviso.
  if (fromWatcher) {
    _mfWatcherSkip = 30;
  }
}

/// "Nova versão X disponível. Deseja atualizar agora?" [Sim] [Agora não].
/// Clicar fora ou Esc = "Agora não". Espera `_mfUpdateBusy` já ligado.
/// `auto`: pergunta automática do modo aviso (espera a sessão remota acabar). O botão manual
/// (Sobre e cartão) passa `false`: quem clicou decidiu, como antes.
void _mfAskUpdate(String version, {bool auto = false}) {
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
      .then((_) async {
    // A sessão começou com a pergunta aberta: "Sim" agora fecharia a sessão. Pergunta de novo
    // quando ela acabar.
    if (auto && accepted && await _mfSessionActive()) {
      _mfAskAfterSession = true;
      _mfUpdateBusy = false;
      return;
    }
    // Respondido (Sim ou Agora não): o vigia não pergunta de novo pela mesma versão, nem se a
    // atualização aceita falhar ou o usuário fechar o andamento (senão volta a cada minuto).
    // Continua valendo o botão "Buscar e atualizar agora" e a proteção dos 7 dias do serviço.
    _mfDismissedVersion = version;
    _mfDismissedAvailable = bind.mainGetOptionSync(key: kMfUpdAvailable);
    if (accepted) {
      _mfRunUpdate();
    } else {
      _mfUpdateBusy = false;
    }
  }).catchError((_) {
    _mfDismissedVersion = version;
    _mfDismissedAvailable = bind.mainGetOptionSync(key: kMfUpdAvailable);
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

/// O usuário parou o serviço ("Parar serviço" grava stop-service=Y e remove o serviço do
/// Windows). Sem ele não há quem instale a atualização (nem quem receba acessos): o pedido
/// cairia no IPC desta própria janela, que recusa, e o usuário só veria "Tente mais tarde".
bool _mfServiceStopped() => mainGetBoolOptionSync(kOptionStopService);

/// "O serviço está parado... Iniciar o serviço agora?" [Agora não] [Iniciar serviço].
/// Espera `_mfUpdateBusy` já ligado; desliga ao fechar.
void _mfAskStartService() {
  var accepted = false;
  gFFI.dialogManager
      .show<void>(
    (setState, close, context) => CustomAlertDialog(
      title: Text(translate('Status')),
      content: Text(translate('mf-update-service-stopped-tip')),
      actions: [
        dialogButton('mf-update-not-now', onPressed: close, isOutline: true),
        dialogButton('Start service', onPressed: () {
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
    tag: _kTagService,
    clickMaskDismiss: true,
  )
      .then((_) async {
    try {
      if (accepted) {
        // Mesmo efeito do link "Iniciar serviço" da tela inicial, mas esperando o resultado
        // (start_service não espera). O Rust instala o serviço com UAC (install_service em
        // src/platform/windows.rs) e, se der certo, termina este processo (exit(0)) e reabre
        // a janela: este await nunca volta. Se voltar, não deu certo (UAC recusado, falha do
        // script ou outra instalação em andamento). Não ler stop-service aqui: o cache de
        // opções da tela atrasa até 1 s e mostraria o valor do meio da instalação.
        await rustDeskWinManager.closeAllSubWindows();
        await mainSetBoolOption(kOptionStopService, false);
        _mfShowResult(translate('mf-update-service-not-started-tip'));
      }
    } finally {
      // Só depois do UAC: um segundo clique com o pedido do Windows aberto não reabre isto.
      _mfUpdateBusy = false;
    }
  }).catchError((_) {
    _mfUpdateBusy = false;
  });
}

/// Pede a atualização ao serviço e mostra o progresso até o instalador fechar o programa.
/// Espera `_mfUpdateBusy` já ligado.
Future<void> _mfRunUpdate() async {
  if (_mfServiceStopped()) {
    _mfAskStartService();
    return;
  }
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
      // Quem respondeu foi esta própria janela (o serviço não está rodando, mesmo sem
      // stop-service=Y): o texto vem de manual_update_allowed() em src/updater/manual.rs.
      if (result['detail'] == 'este processo não é o serviço') {
        finish(translate('mf-update-service-unreachable-tip'));
      } else {
        finish(translate('mf-update-failed-tip'));
      }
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
          finish(translate('mf-update-service-unreachable-tip'));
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
