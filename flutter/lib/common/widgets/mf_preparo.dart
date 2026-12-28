// MF Suporte (r17): "Ligar a distância", nas Configurações (atrás do cadeado). Quem muda o Windows é o serviço
// (src/mf_prep.rs); aqui só a escolha e a situação que ele informa.
import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../../common.dart';
import '../../models/platform_model.dart';

const _intervalo = Duration(seconds: 1);
const _maxConsultas = 60;

const _motivos = {
  'sem_cabo': 'mf-prep-no-cable',
  'sem_funcao': 'mf-prep-no-wake',
  'sem_hibernar': 'mf-prep-no-hibernate',
};

/// Conteúdo do bloco: os três modos, a caixa de hibernar e a linha de situação.
class MfPreparo extends StatefulWidget {
  final bool habilitado;

  const MfPreparo({Key? key, required this.habilitado}) : super(key: key);

  @override
  State<MfPreparo> createState() => _MfPreparoState();
}

class _MfPreparoState extends State<MfPreparo> {
  Map<String, dynamic>? _situacao; // null: o serviço ainda não respondeu
  bool _consultou = false;
  bool _ocupado = false;
  Map<String, dynamic>? _naFila; // escolha feita durante uma consulta
  int _consultas = 0;
  Timer? _relogio;

  @override
  void initState() {
    super.initState();
    _pedir();
  }

  @override
  void didUpdateWidget(MfPreparo antigo) {
    super.didUpdateWidget(antigo);
    // O cadeado abriu: a situação pode ter mudado desde que a página foi montada.
    if (widget.habilitado && !antigo.habilitado) {
      _consultas = 0;
      _pedir();
    }
  }

  @override
  void dispose() {
    _relogio?.cancel();
    super.dispose();
  }

  /// Sem `mudanca`, só consulta. Um pedido de cada vez.
  Future<void> _pedir([Map<String, dynamic>? mudanca]) async {
    if (_ocupado) {
      if (mudanca != null) _naFila = {...?_naFila, ...mudanca};
      return;
    }
    _ocupado = true;
    _relogio?.cancel();
    if (mudanca != null) _consultas = 0;
    Map<String, dynamic>? situacao;
    try {
      final resposta = await bind.mainGetCommon(
          key: mudanca == null
              ? 'mf-preparo'
              : 'mf-preparo-mudar:${jsonEncode(mudanca)}');
      if (resposta.isNotEmpty) {
        situacao = jsonDecode(resposta) as Map<String, dynamic>;
      }
    } catch (e) {
      debugPrint('mf preparo: falha ao falar com o serviço: $e');
    }
    _ocupado = false;
    if (!mounted) return;
    setState(() {
      _consultou = true;
      _situacao = situacao;
    });
    final proxima = _naFila;
    if (proxima != null) {
      _naFila = null;
      await _pedir(proxima);
      return;
    }
    // Aplicando, ou o serviço ainda não respondeu: pergunta de novo.
    if ((situacao == null || situacao['aplicando'] == true) &&
        _consultas < _maxConsultas) {
      _consultas++;
      _relogio = Timer(_intervalo, _pedir);
    }
  }

  void _mudar(Map<String, dynamic> mudanca) {
    if (_podeMudar) _pedir(mudanca);
  }

  bool get _podeMudar => widget.habilitado && _situacao != null;

  /// Linha clicável inteira, com o mesmo recuo e a mesma letra dos blocos vizinhos.
  Widget _linha(
      {required Widget marca,
      required String texto,
      required VoidCallback aoTocar}) {
    return InkWell(
      borderRadius: BorderRadius.circular(6),
      onTap: _podeMudar ? aoTocar : null,
      child: Row(children: [
        marca,
        const SizedBox(width: 5),
        Expanded(
          child: Text(translate(texto),
              style: TextStyle(
                  fontSize: 15,
                  color: disabledTextColor(context, _podeMudar))),
        ),
      ]),
    );
  }

  Widget _modo(String valor, String texto) {
    void escolher() => _mudar({'modo': valor});
    return _linha(
      // O toque vai para a linha: o Radio já marcado ignora o clique, e ele vale como nova tentativa depois de falhar.
      marca: IgnorePointer(
        child: Radio<String>(
          value: valor,
          groupValue: _situacao?['modo'] as String?,
          onChanged: _podeMudar ? (_) => escolher() : null,
        ),
      ),
      texto: texto,
      aoTocar: escolher,
    );
  }

  /// Texto da situação e se ele é um problema.
  (String, bool)? _textoDaSituacao() {
    final s = _situacao;
    if (s == null) {
      return _consultou ? (translate('mf-prep-service-tip'), true) : null;
    }
    if (s['aplicando'] == true) return (translate('mf-prep-applying'), false);
    switch (s['situacao']) {
      case 'aplicado':
        return (translate('mf-prep-applied'), false);
      case 'reiniciar':
        return (translate('mf-prep-restart'), false);
      case 'falhou':
        // Só o hibernar não deu: o modo está valendo.
        if (s['motivo'] == 'sem_hibernar' && s['modo_aplicado'] == true) {
          final texto = translate('mf-prep-partial');
          return (
            s['reiniciar'] == true
                ? '$texto ${translate('mf-prep-partial-restart')}'
                : texto,
            true
          );
        }
        final motivo = translate(_motivos[s['motivo']] ?? 'mf-prep-error');
        return ('${translate('mf-prep-failed')}: $motivo', true);
      default:
        return null;
    }
  }

  @override
  Widget build(BuildContext context) {
    final hibernar = _situacao?['hibernar'] == true;
    final situacao = _textoDaSituacao();
    void trocarHibernar() => _mudar({'hibernar': !hibernar});
    return Padding(
      padding: const EdgeInsets.only(left: 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _modo('', 'mf-prep-off'),
          _modo('ligar', 'mf-prep-wake'),
          _modo('sempre', 'mf-prep-always-on'),
          _linha(
            marca: Checkbox(
              value: hibernar,
              onChanged: _podeMudar ? (_) => trocarHibernar() : null,
            ),
            texto: 'mf-prep-hibernate',
            aoTocar: trocarHibernar,
          ),
          if (_situacao?['bateria'] == true)
            Padding(
              padding: const EdgeInsets.only(left: 5, top: 8),
              child: Text(translate('mf-prep-battery-tip'),
                  style: const TextStyle(fontSize: 13)),
            ),
          if (situacao != null)
            Padding(
              padding: const EdgeInsets.only(left: 5, top: 8),
              child: Text(situacao.$1,
                  style: TextStyle(
                      fontSize: 13,
                      color: situacao.$2
                          ? Theme.of(context).colorScheme.error
                          : null)),
            ),
          if (_situacao?['devolucao_pendente'] == true)
            Padding(
              padding: const EdgeInsets.only(left: 5, top: 8),
              child: Text(translate('mf-prep-pending-return'),
                  style: TextStyle(
                      fontSize: 13,
                      color: Theme.of(context).colorScheme.error)),
            ),
        ],
      ),
    );
  }
}
