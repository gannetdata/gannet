{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro update_sent_alerts(alert_ids, sent_at) %}
    {% if execute %}
        {% if alert_ids %}
            {% set update_sent_alerts_query = gannet_cli.get_update_sent_alerts_query(alert_ids, sent_at) %}
            {% do gannet.run_query(update_sent_alerts_query) %}
        {% endif %}
    {% endif %}
{% endmacro %}

{% macro get_update_sent_alerts_query(alert_ids, sent_at) %}
    {% do return(adapter.dispatch("get_update_sent_alerts_query", "gannet_cli")(alert_ids, sent_at)) %}
{% endmacro %}

{% macro default__get_update_sent_alerts_query(alert_ids, sent_at) %}
    update {{ ref('gannet_cli', 'alerts_v2') }}
    set status = 'sent',
        sent_at = {{ gannet.gn_cast_as_timestamp(gannet.gn_quote(sent_at)) }},
        updated_at = {{ gannet.gn_current_timestamp() }}
    where alert_id in {{ gannet.strings_list_to_tuple(alert_ids) }}
        and status = 'pending'
        and {{ gannet.gn_cast_as_timestamp('detected_at') }} >= {{ gannet_cli.get_alerts_time_limit() }}
{% endmacro %}

{% macro clickhouse__get_update_sent_alerts_query(alert_ids, sent_at) %}
    ALTER TABLE {{ ref('gannet_cli', 'alerts_v2') }}
    UPDATE status = 'sent',
        sent_at = {{ gannet.gn_cast_as_timestamp(gannet.gn_quote(sent_at)) }},
        updated_at = {{ gannet.gn_current_timestamp() }}
    WHERE alert_id in {{ gannet.strings_list_to_tuple(alert_ids) }}
        and status = 'pending'
        and {{ gannet.gn_cast_as_timestamp('detected_at') }} >= {{ gannet_cli.get_alerts_time_limit() }}
{% endmacro %}
