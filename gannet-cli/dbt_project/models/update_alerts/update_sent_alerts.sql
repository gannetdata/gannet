{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{{
  config(
    materialized = 'nothing',
    )
}}

-- depends_on: {{ ref('alerts_v2') }}

{% do gannet_cli.update_sent_alerts(var("alert_ids"), var("sent_at")) %}
{{ gannet.no_results_query() }}
