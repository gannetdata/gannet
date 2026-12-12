{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% macro get_alerts_time_limit(days_back=31) %}
    {% set today = gannet.gn_date_trunc('day', gannet.gn_current_timestamp()) %}
    {% set datetime_limit = gannet.gn_dateadd('day', days_back * -1, today) %}
    {{ return(gannet.gn_cast_as_timestamp(datetime_limit)) }}
{% endmacro %}
